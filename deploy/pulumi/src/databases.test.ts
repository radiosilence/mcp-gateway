import * as k8s from "@pulumi/kubernetes";
import * as pulumi from "@pulumi/pulumi";
import { beforeAll, describe, expect, it } from "vitest";
import { createMcpGateway } from "./mcp-gateway.ts";

/** What the component makes, by its Pulumi name. */
const made = new Map<string, { type: string; inputs: any }>();

beforeAll(async () => {
  await pulumi.runtime.setMocks({
    newResource: ({ type, name, inputs }) => {
      made.set(name, { type, inputs });
      const result = type.startsWith("random:") && { result: `password-of-${name}` };
      return { id: name, state: { ...inputs, ...result, base64: "AA==" } };
    },
    call: () => ({}),
  });
  const provider = new k8s.Provider("test");
  createMcpGateway(
    provider,
    "ns",
    { mcps: [] },
    {
      hostname: "mcp.example.test",
      authHostname: "auth.example.test",
      oidcClientId: "id",
      oidcClientSecret: "secret",
      hydraCallers: { admin: [], public: [] },
    },
  );
  await pulumi.runtime.disconnect();
});

/** The Secret's keys that a workload's pods are given, by env var. */
const secretsOf = (name: string): Record<string, string> =>
  Object.fromEntries(
    made
      .get(name)!
      .inputs.spec.template.spec.containers.flatMap((c: any) => c.env ?? [])
      .filter((e: any) => e.valueFrom)
      .map((e: any) => [e.name, e.valueFrom.secretKeyRef.key]),
  );

/** The Secret's data, which the mocks are handed marked as secret. */
const secretData = (): Record<string, string> =>
  made.get("mcp-gateway-secrets")!.inputs.stringData.value;

const password = (name: string) => `password-of-${name}`;
const host = "mcp-gateway-postgres:5432";

describe("the databases", () => {
  it("are each reached as a user of their own", () => {
    const data = secretData();
    expect(secretsOf("mcp-gateway").DATABASE_URL).toBe("gateway-db-url");
    expect(data["gateway-db-url"]).toBe(
      `postgres://mcp_gateway:${password("mcp-gateway-pg-gateway")}@${host}/mcp_gateway`,
    );
    for (const name of ["mcp-gateway-hydra", "mcp-gateway-hydra-migrate"])
      expect(secretsOf(name).DSN).toBe("hydra-db-url");
    expect(data["hydra-db-url"]).toBe(
      `postgres://hydra:${password("mcp-gateway-pg-hydra")}@${host}/hydra?sslmode=disable`,
    );
  });

  it("give the superuser's password to Postgres and the Job alone", () => {
    const superuser = ["postgres-password", "database-url", "hydra-dsn"];
    const given = [...made]
      .filter(([, { inputs }]) => inputs.spec?.template)
      .filter(([name]) => Object.values(secretsOf(name)).some((key) => superuser.includes(key)))
      .map(([name]) => name);
    expect(given.sort()).toEqual(["mcp-gateway-postgres", "mcp-gateway-postgres-owners"]);
  });

  // jaritanet's backup signs in with these.
  it("keep the superuser and its password where a backup looks for them", () => {
    expect(made.get("mcp-gateway-secrets")!.inputs.metadata.name).toBe("mcp-gateway-secrets");
    expect(secretData()["postgres-password"]).toBe(password("mcp-gateway-pg"));
    const [{ env }] = made.get("mcp-gateway-postgres")!.inputs.spec.template.spec.containers;
    expect(env).toContainEqual({ name: "POSTGRES_USER", value: "mcpgw" });
  });

  it("let the Job through to Postgres", () => {
    const { spec } = made.get("mcp-gateway-postgres-netpol")!.inputs;
    const { labels } = made.get("mcp-gateway-postgres-owners")!.inputs.spec.template.metadata;
    expect(spec.ingress[0].from).toContainEqual({ podSelector: { matchLabels: labels } });
  });
});
