import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import * as k8s from "@pulumi/kubernetes";
import * as pulumi from "@pulumi/pulumi";
import * as random from "@pulumi/random";
import * as yaml from "yaml";
import type * as z from "zod";
import type { Deployed } from "./contract.ts";
import { HYDRA_USER, UNTRACKED, VERSIONS } from "./versions.ts";
import { McpGatewayConfSchema } from "./mcp-gateway.schemas.ts";

const SECRETS_NAME = "mcp-gateway-secrets";
/** The Job that gives each database to its user, and its pods' `app` label. */
const PG_OWNERS = "mcp-gateway-postgres-owners";

/** Beside `src` and `dist` alike, and read by docker-compose.yml too. */
const OWNER_SQL = readFileSync(
  new URL("../sql/owner.sql", import.meta.url),
  "utf8",
);

/**
 * What every pod and container here runs under. None of them needs root, a
 * capability, a setuid binary or the Kubernetes API (each pod also mounts no
 * service account token), and each is reachable from the internet directly or
 * one hop behind the gateway, so whatever compromises one gets none of those.
 * The pod-level half also covers any container added later, ephemeral debug
 * containers included: `kubectl debug` here needs a non-root image.
 */
const POD_CONFINED = {
  runAsNonRoot: true,
  seccompProfile: { type: "RuntimeDefault" },
};
const CONFINED = {
  allowPrivilegeEscalation: false,
  capabilities: { drop: ["ALL"] },
};
/** An env `valueFrom` pointing at a key in the stack's Secret. */
const secretRef = (key: string) => ({
  valueFrom: { secretKeyRef: { name: SECRETS_NAME, key } },
});

/**
 * The registry the gateway boots from: which MCPs it fronts, what each one is
 * called, and what it needs from the user.
 *
 * Keys are snake_case because this is the gateway's format, not ours. Backend
 * URLs are derived from the Services declared beside them, so config says which
 * MCPs exist and never where they live.
 *
 * Handed over whole in an env var rather than mounted as a file: a ConfigMap
 * edited under a running pod is invisible to it, whereas env is part of the pod
 * spec, so changing an MCP rolls the gateway onto it.
 */
/**
 * Bare service name rather than an FQDN: everything addressed here lives in the
 * same namespace as the pod doing the lookup, so the search path resolves it.
 * It also keeps the namespace out of eagerly-built strings — it is an Output,
 * and the registry YAML is assembled synchronously, so interpolating it there
 * silently embedded Pulumi's "cannot call toString on an Output" error into the
 * Postgres DSN.
 */
const sameNamespaceDns = (name: string) => name;

export function mcpRegistry(
  mcps: z.infer<typeof McpGatewayConfSchema>["mcps"],
  svcDns: (name: string) => string,
) {
  return yaml.stringify(
    mcps.map((m) => {
      const base = m.url
        ? m.url.replace(/\/+$/, "")
        : `http://${svcDns(`mcp-gateway-mcp-${m.id}`)}:${m.port}`;
      const url = (path: string) => `${base}${path}`;
      return {
        id: m.id,
        name: m.name,
        backend: url(m.path),
        ...(m.noAuth && { no_auth: true }),
        ...(m.credentialHeader && { credential_header: m.credentialHeader }),
        ...(m.fields?.length && {
          fields: m.fields.map((f) => ({
            id: f.id,
            label: f.label,
            header: f.header,
            ...(f.secret !== undefined && { secret: f.secret }),
            ...(f.autocomplete && { autocomplete: f.autocomplete }),
            ...(f.default && { default: f.default }),
            ...(f.hint && { hint: f.hint }),
            ...(f.required !== undefined && { required: f.required }),
            ...(f.optionsQuery && { options_query: f.optionsQuery }),
            ...(f.syncMutation && { sync_mutation: f.syncMutation }),
          })),
        }),
        ...(m.graphqlPath && { graphql: url(m.graphqlPath) }),
        ...(m.keyHelpUrl && { key_help_url: m.keyHelpUrl }),
        ...(m.keyHint && { key_hint: m.keyHint }),
        ...(m.verify && { verify: m.verify }),
      };
    }),
  );
}

type Labels = Record<string, string>;
export type HydraCallers = { admin: Labels[]; public: Labels[] };

/**
 * Hydra's ingress rules: each port to this gateway plus the callers named for
 * it.
 *
 * The gateway is on both so neither rule's `from` is ever empty, since an empty
 * `from` admits every source. An empty label set is refused for the same
 * reason: `matchLabels: {}` selects every pod in the namespace.
 */
export function hydraIngress(callers: HydraCallers) {
  const from = (labels: Labels[]) =>
    [{ app: "mcp-gateway" }, ...labels].map((matchLabels) => {
      if (!Object.keys(matchLabels).length)
        throw new Error(
          "hydraCallers: an empty label set selects every pod in the namespace",
        );
      return { podSelector: { matchLabels } };
    });
  const port = (n: number) => [{ protocol: "TCP", port: n }];
  return [
    { from: from(callers.admin), ports: port(4445) },
    { from: from(callers.public), ports: port(4444) },
  ];
}

/**
 * The MCP Gateway stack: an OAuth-fronted gateway for self-hosted MCP servers.
 *
 * Three deployments in one namespace, wired together:
 *  - postgres      — one instance, two DBs (gateway + hydra), hostPath PV. A Job
 *                    gives each DB to a user of its own.
 *  - hydra         — Ory Hydra (the OAuth AS). A migrate Job runs first. Its
 *                    public API is exposed at the auth hostname; admin is
 *                    in-cluster only.
 *  - gateway       — the Rust axum app: OAuth resource server + credential vault
 *                    + dashboard, routing /<id> to each backend MCP.
 *  - backends      — one Deployment per registered MCP (e.g. fastmail-cli
 *                    mcp --http), reached in-cluster; the gateway injects the
 *                    per-user credential.
 *
 * Generated secrets (Postgres passwords, Hydra SECRETS_SYSTEM, TOKEN_ENC_KEY)
 * never leave the cluster — created here via @pulumi/random and wired with
 * secretKeyRef. The only externally-provided secrets are the GitHub OAuth app
 * credentials (env → this module).
 *
 * This is a bespoke module (not the generic `createService` template) because it
 * needs secretKeyRef env, a migrate Job, and a ConfigMap — none of which the
 * template supports.
 */
export function createMcpGateway(
  provider: k8s.Provider,
  namespace: pulumi.Input<string>,
  confArgs: z.input<typeof McpGatewayConfSchema>,
  secrets: {
    /** Where the gateway is published. */
    hostname: string;
    /**
     * This gateway's own registration at the issuer, as an ordinary relying
     * party. Generated by the identity provider, which derives the redirect URI
     * from the hostname below — so neither is typed anywhere.
     */
    oidcClientId: pulumi.Input<string>;
    oidcClientSecret: pulumi.Input<string>;
    /**
     * Where the authorization server stands, and where the identity provider
     * answers its challenges — the same hostname, split by path.
     *
     * An argument rather than this component's config: it is one address read
     * once at the top level and handed to everything that needs it, the shape
     * `vpnEntryLabel` uses so two readers cannot disagree about it. Hydra is
     * deployed here for historical reasons; the login screen is not this
     * gateway's to name.
     */
    authHostname: string;
    /**
     * Pods in this namespace that call Hydra directly, as label sets; every
     * other pod is refused at both of its ports.
     *
     * `admin` answers without authenticating its caller and can accept a login
     * as anyone, so it names the identity provider answering Hydra's
     * challenges and nothing else. `public` names the ingress, and any
     * relying party that exchanges codes in-cluster rather than through it.
     * This gateway is admitted to both. Leaving a caller out breaks sign-in
     * for whatever it serves; an empty label set throws, since it would
     * select every pod.
     */
    hydraCallers: HydraCallers;
  },
) {
  const conf = McpGatewayConfSchema.parse(confArgs);
  const opts = { provider };

  // --- Generated secrets ---
  // NB: random.* resources use the default provider — passing the k8s provider
  // here makes Pulumi look for `random:...` types on the k8s provider and fail
  // with "unrecognized resource type".
  const pgPassword = new random.RandomPassword("mcp-gateway-pg", {
    length: 32,
    special: false,
  });
  const gatewayDbPassword = new random.RandomPassword("mcp-gateway-pg-gateway", {
    length: 32,
    special: false,
  });
  const hydraDbPassword = new random.RandomPassword("mcp-gateway-pg-hydra", {
    length: 32,
    special: false,
  });
  const hydraSystemSecret = new random.RandomPassword(
    "mcp-gateway-hydra-system",
    { length: 48, special: false },
  );
  // 32 random bytes, base64 — the token-encryption master key.
  const tokenEncKey = new random.RandomBytes("mcp-gateway-token-enc", {
    length: 32,
  });

  // One instance, two databases: the gateway's vault and Hydra's. They share it
  // deliberately — the two must agree on who a subject is, and a second
  // datastore would be a second thing to back up for three tables.
  //
  // Each belongs to a user of the same name, which cannot reach the other: Hydra's
  // says who everybody is, so a way into the vault must not be a way into it.
  // `pgUser` is the superuser the server was made with. No service signs in as it;
  // the Job below does, and so does a deployment's backup, with
  // `postgres-password` from the Secret.
  const pgUser = "mcpgw";
  const pgDb = "mcp_gateway";
  const hydraDb = "hydra";
  const pgHost = "mcp-gateway-postgres";
  const pgUrl = (
    user: string,
    password: random.RandomPassword,
    database: string,
  ) =>
    pulumi.interpolate`postgres://${user}:${password.result}@${sameNamespaceDns(pgHost)}:5432/${database}`;

  const secret = new k8s.core.v1.Secret(
    "mcp-gateway-secrets",
    {
      metadata: { name: "mcp-gateway-secrets", namespace },
      stringData: {
        "postgres-password": pgPassword.result,
        "gateway-db-password": gatewayDbPassword.result,
        "gateway-db-url": pgUrl(pgDb, gatewayDbPassword, pgDb),
        "hydra-db-password": hydraDbPassword.result,
        "hydra-db-url": pulumi.interpolate`${pgUrl(hydraDb, hydraDbPassword, hydraDb)}?sslmode=disable`,
        // What the pods of 0.23.2 and earlier read. One that restarts before an
        // update has replaced it still needs them.
        "database-url": pgUrl(pgUser, pgPassword, pgDb),
        "hydra-dsn": pulumi.interpolate`${pgUrl(pgUser, pgPassword, hydraDb)}?sslmode=disable`,
        "hydra-system-secret": hydraSystemSecret.result,
        "token-enc-key": tokenEncKey.base64,
        "oidc-client-secret": pulumi.output(secrets.oidcClientSecret),
      },
    },
    opts,
  );

  // --- Postgres (one instance, hydra DB created by an initdb ConfigMap) ---
  const pgInit = new k8s.core.v1.ConfigMap(
    "mcp-gateway-postgres-initdb",
    {
      metadata: { name: "mcp-gateway-postgres-initdb", namespace },
      data: { "initdb.sql": `CREATE DATABASE ${hydraDb};\n` },
    },
    opts,
  );

  // Dynamically provisioned by the cluster's default StorageClass (on jaritanet
  // that's microk8s-hostpath, which creates the volume wherever it likes). No
  // hand-rolled PV / node pinning — these are tiny tables, we just want them to
  // persist. `undefined` storageClassName means "use the default SC".
  const pgPvc = new k8s.core.v1.PersistentVolumeClaim(
    "mcp-gateway-postgres-pvc",
    {
      metadata: { name: "mcp-gateway-postgres-pvc", namespace },
      spec: {
        accessModes: ["ReadWriteOnce"],
        resources: { requests: { storage: "2Gi" } },
        storageClassName: conf.postgresStorageClass,
      },
    },
    // An immutable spec change (e.g. storageClassName) forces a replace; delete
    // the old claim first, else the fixed name collides with the replacement.
    { deleteBeforeReplace: true, provider },
  );

  const pgDeploy = new k8s.apps.v1.Deployment(
    "mcp-gateway-postgres",
    {
      metadata: { name: pgHost, namespace },
      spec: {
        replicas: 1,
        strategy: { type: "Recreate" },
        selector: { matchLabels: { app: pgHost } },
        template: {
          metadata: { labels: { app: pgHost } },
          spec: {
            ...(conf.node && {
              nodeSelector: { "kubernetes.io/hostname": conf.node },
            }),
            automountServiceAccountToken: false,
            securityContext: POD_CONFINED,
            containers: [
              {
                name: "postgres",
                image: UNTRACKED.postgres,
                env: [
                  { name: "POSTGRES_USER", value: pgUser },
                  { name: "POSTGRES_DB", value: pgDb },
                  {
                    name: "POSTGRES_PASSWORD",
                    ...secretRef("postgres-password"),
                  },
                  { name: "PGDATA", value: "/var/lib/postgresql/data/pgdata" },
                ],
                ports: [{ containerPort: 5432 }],
                // The image's postgres user. Started as root, the entrypoint
                // drops privileges through gosu, whose setuid never returns on
                // Ubuntu's 7.0.0-42 kernel; started as this user it runs
                // postgres directly. The data directory is already its own.
                securityContext: { ...CONFINED, runAsUser: 999, runAsGroup: 999 },
                volumeMounts: [
                  { name: "data", mountPath: "/var/lib/postgresql/data" },
                  { name: "initdb", mountPath: "/docker-entrypoint-initdb.d" },
                ],
                readinessProbe: {
                  exec: {
                    command: ["pg_isready", "-U", pgUser, "-d", pgDb],
                  },
                  initialDelaySeconds: 5,
                  periodSeconds: 5,
                },
              },
            ],
            volumes: [
              {
                name: "data",
                persistentVolumeClaim: { claimName: pgPvc.metadata.name },
              },
              { name: "initdb", configMap: { name: pgInit.metadata.name } },
            ],
          },
        },
      },
    },
    { deleteBeforeReplace: true, provider },
  );

  const pgService = new k8s.core.v1.Service(
    "mcp-gateway-postgres-service",
    {
      metadata: { name: pgHost, namespace },
      spec: {
        selector: { app: pgHost },
        ports: [{ port: 5432, targetPort: 5432 }],
      },
    },
    opts,
  );

  // Postgres holds the encrypted credential vault + Hydra's DB — only the
  // gateway, Hydra and the Job below connect to it.
  const pgPolicy = new k8s.networking.v1.NetworkPolicy(
    "mcp-gateway-postgres-netpol",
    {
      metadata: { name: "mcp-gateway-postgres", namespace },
      spec: {
        podSelector: { matchLabels: { app: pgHost } },
        policyTypes: ["Ingress"],
        ingress: [
          {
            from: [
              { podSelector: { matchLabels: { app: "mcp-gateway" } } },
              { podSelector: { matchLabels: { app: "mcp-gateway-hydra" } } },
              { podSelector: { matchLabels: { app: PG_OWNERS } } },
            ],
            ports: [{ protocol: "TCP", port: 5432 }],
          },
        ],
      },
    },
    opts,
  );

  // Gives each database to its user. A Job rather than an init script, which the
  // image runs only on an empty volume: this also moves over a server from before
  // the users existed, without restarting it. Whatever is connected as the
  // superuser meanwhile is unaffected, and nothing signs in as the new users until
  // it has finished.
  const pgOwnerSql = new k8s.core.v1.ConfigMap(
    "mcp-gateway-postgres-owner-sql",
    {
      metadata: { name: "mcp-gateway-postgres-owner-sql", namespace },
      data: { "owner.sql": OWNER_SQL },
    },
    opts,
  );
  const pgOwners = new k8s.batch.v1.Job(
    PG_OWNERS,
    {
      metadata: {
        // Named for what it does, so a new password or script is a new Job.
        name: pulumi
          .all([gatewayDbPassword.result, hydraDbPassword.result])
          .apply((passwords) => {
            const hash = createHash("sha256");
            for (const part of [OWNER_SQL, ...passwords]) hash.update(`${part}\0`);
            return `${PG_OWNERS}-${hash.digest("hex").slice(0, 10)}`;
          }),
        namespace,
        // One that has failed for good is made again by the next update.
        annotations: { "pulumi.com/replaceUnready": "true" },
      },
      spec: {
        backoffLimit: 5,
        template: {
          metadata: { labels: { app: PG_OWNERS } },
          spec: {
            // A pod per attempt, so the log of a failed one stays.
            restartPolicy: "Never",
            automountServiceAccountToken: false,
            securityContext: POD_CONFINED,
            containers: [
              { database: pgDb, password: "gateway-db-password" },
              { database: hydraDb, password: "hydra-db-password" },
            ].map(({ database, password }) => ({
              name: database.replaceAll("_", "-"),
              image: UNTRACKED.postgres,
              command: ["psql", "-X", "-f", "/sql/owner.sql"],
              env: [
                { name: "PGHOST", value: sameNamespaceDns(pgHost) },
                { name: "PGDATABASE", value: database },
                { name: "PGUSER", value: pgUser },
                { name: "PGPASSWORD", ...secretRef("postgres-password") },
                { name: "PGCONNECT_TIMEOUT", value: "10" },
                { name: "OWNER", value: database },
                { name: "OWNER_PASSWORD", ...secretRef(password) },
              ],
              // The image's postgres user.
              securityContext: { ...CONFINED, runAsUser: 999, runAsGroup: 999 },
              volumeMounts: [{ name: "sql", mountPath: "/sql" }],
            })),
            volumes: [
              { name: "sql", configMap: { name: pgOwnerSql.metadata.name } },
            ],
          },
        },
      },
    },
    { dependsOn: [secret, pgDeploy, pgService, pgPolicy], provider },
  );

  // --- Hydra: migrate Job, then Deployment + public/admin Services ---
  const hydraImage = UNTRACKED.hydra;
  const hydraEnvCommon = [
    { name: "DSN", ...secretRef("hydra-db-url") },
    { name: "SECRETS_SYSTEM", ...secretRef("hydra-system-secret") },
  ];

  const migrateJob = new k8s.batch.v1.Job(
    "mcp-gateway-hydra-migrate",
    {
      metadata: {
        // Suffix ties the Job name to the secret (Jobs are immutable, so a new
        // secret forces a new Job). Lowercase it — k8s names are RFC 1123.
        name: pulumi.interpolate`mcp-gateway-hydra-migrate-${hydraSystemSecret.result.apply((s) => s.slice(0, 6).toLowerCase())}`,
        namespace,
        // One that has failed for good is made again by the next update.
        annotations: { "pulumi.com/replaceUnready": "true" },
      },
      spec: {
        backoffLimit: 5,
        template: {
          metadata: {
            // Postgres' NetworkPolicy admits pods by their `app` label, and a
            // Job's pod otherwise carries nothing but job-name and
            // controller-uid. Without this the
            // migration is dropped rather than refused, so it presents as a
            // dial timeout to a Service that plainly has endpoints. It went
            // unnoticed while the cluster ran flannel, which enforces no
            // policy at all; Cilium does.
            labels: { app: "mcp-gateway-hydra" },
          },
          spec: {
            // A pod per attempt, so the log of a failed one stays.
            restartPolicy: "Never",
            automountServiceAccountToken: false,
            securityContext: POD_CONFINED,
            containers: [
              {
                name: "migrate",
                image: hydraImage,
                args: ["migrate", "sql", "up", "-e", "--yes"],
                env: [{ name: "DSN", ...secretRef("hydra-db-url") }],
                securityContext: { ...CONFINED, ...HYDRA_USER },
              },
            ],
          },
        },
      },
    },
    // Needs Hydra's user, and its database to be that user's, before it can run
    // the Hydra schema migration.
    { dependsOn: [pgOwners], provider },
  );

  new k8s.apps.v1.Deployment(
    "mcp-gateway-hydra",
    {
      metadata: { name: "mcp-gateway-hydra", namespace },
      spec: {
        replicas: 1,
        selector: { matchLabels: { app: "mcp-gateway-hydra" } },
        template: {
          metadata: { labels: { app: "mcp-gateway-hydra" } },
          spec: {
            ...(conf.node && {
              nodeSelector: { "kubernetes.io/hostname": conf.node },
            }),
            automountServiceAccountToken: false,
            securityContext: POD_CONFINED,
            containers: [
              {
                name: "hydra",
                image: hydraImage,
                args: ["serve", "all"],
                env: [
                  ...hydraEnvCommon,
                  {
                    name: "URLS_SELF_ISSUER",
                    value: `https://${secrets.authHostname}`,
                  },
                  // Delegated to the identity provider rather than to this
                  // gateway. Hydra takes one login provider for the whole
                  // authorization server, so while these pointed here, this
                  // gateway was the login screen for every client of it — and
                  // an unhealthy replica was intermittent login failures on
                  // services with nothing else to do with it. Reverting is
                  // these three values.
                  {
                    name: "URLS_LOGIN",
                    value: `https://${secrets.authHostname}/auth/login`,
                  },
                  {
                    name: "URLS_CONSENT",
                    value: `https://${secrets.authHostname}/auth/consent`,
                  },
                  {
                    name: "WEBFINGER_OIDC_DISCOVERY_CLIENT_REGISTRATION_URL",
                    value: `https://${secrets.authHostname}/register`,
                  },
                  { name: "SERVE_COOKIES_SAME_SITE_MODE", value: "Lax" },
                  // No `SERVE_TLS_ALLOW_TERMINATION_FROM`: Hydra consults it
                  // only when `serve.tls.enabled` is set, and here the ingress
                  // terminates TLS and Hydra serves plain HTTP. Secure cookies
                  // and the https issuer follow from running without --dev.
                  { name: "OAUTH2_EXPOSE_INTERNAL_ERRORS", value: "false" },
                ],
                ports: [
                  { name: "public", containerPort: 4444 },
                  { name: "admin", containerPort: 4445 },
                ],
                // Over loopback inside the pod, so the probe never crosses the
                // NetworkPolicy below and works whatever the CNI does with
                // node-originated traffic. The pinned image is Alpine and ships
                // busybox wget, which exits non-zero on an HTTP error.
                readinessProbe: {
                  exec: {
                    command: [
                      "wget",
                      "-q",
                      "-O",
                      "/dev/null",
                      "http://127.0.0.1:4445/health/ready",
                    ],
                  },
                  initialDelaySeconds: 5,
                  periodSeconds: 10,
                },
                securityContext: { ...CONFINED, ...HYDRA_USER },
              },
            ],
          },
        },
      },
    },
    // Serve only after the schema migration has completed.
    { dependsOn: [migrateJob], provider },
  );

  // Public API — named `<x>-service` so createIngressRoute can front it (port
  // 80 → 4444). Reached by Claude at auth.<domain>.
  new k8s.core.v1.Service(
    "mcp-gateway-hydra-public-service",
    {
      metadata: { name: "mcp-gateway-hydra-service", namespace },
      spec: {
        selector: { app: "mcp-gateway-hydra" },
        ports: [{ port: 80, targetPort: 4444 }],
      },
    },
    opts,
  );
  // Admin API — ClusterIP, internal only. NEVER fronted by an IngressRoute.
  new k8s.core.v1.Service(
    "mcp-gateway-hydra-admin-service",
    {
      metadata: { name: "mcp-gateway-hydra-admin", namespace },
      spec: {
        selector: { app: "mcp-gateway-hydra" },
        ports: [{ port: 4445, targetPort: 4445 }],
      },
    },
    opts,
  );

  // --- Backend MCPs (one Deployment + Service each) ---
  // Backends given by URL are someone else's to deploy and to confine.
  for (const b of conf.mcps.filter((m): m is typeof m & { image: string } => !!m.image)) {
    new k8s.apps.v1.Deployment(
      `mcp-gateway-backend-${b.id}`,
      {
        metadata: { name: `mcp-gateway-mcp-${b.id}`, namespace },
        spec: {
          replicas: 1,
          selector: { matchLabels: { app: `mcp-gateway-mcp-${b.id}` } },
          template: {
            metadata: {
              labels: {
                app: `mcp-gateway-mcp-${b.id}`,
                "mcp-gateway/role": "backend",
              },
            },
            spec: {
              automountServiceAccountToken: false,
              securityContext: POD_CONFINED,
              containers: [
                {
                  name: "mcp",
                  image: b.image,
                  args: b.args,
                  ports: [{ containerPort: b.port }],
                  // The image's own uid unless the backend states one; see
                  // `McpSchema.runAsUser`.
                  securityContext: {
                    ...CONFINED,
                    ...(b.runAsUser !== undefined && { runAsUser: b.runAsUser }),
                    ...(b.runAsGroup !== undefined && { runAsGroup: b.runAsGroup }),
                  },
                },
              ],
            },
          },
        },
      },
      opts,
    );
    new k8s.core.v1.Service(
      `mcp-gateway-backend-${b.id}-service`,
      {
        metadata: { name: `mcp-gateway-mcp-${b.id}`, namespace },
        spec: {
          selector: { app: `mcp-gateway-mcp-${b.id}` },
          ports: [{ port: b.port, targetPort: b.port }],
        },
      },
      opts,
    );
  }

  // --- Gateway (the Rust app) ---
  new k8s.apps.v1.Deployment(
    "mcp-gateway",
    {
      metadata: { name: "mcp-gateway", namespace },
      spec: {
        replicas: conf.replicas,
        selector: { matchLabels: { app: "mcp-gateway" } },
        template: {
          metadata: { labels: { app: "mcp-gateway" } },
          spec: {
            automountServiceAccountToken: false,
            securityContext: POD_CONFINED,
            containers: [
              {
                name: "mcp-gateway",
                image: VERSIONS.gateway,
                imagePullPolicy: "IfNotPresent",
                ports: [{ name: "http", containerPort: 8080 }],
                env: [
                  { name: "BIND_ADDR", value: "0.0.0.0:8080" },
                  { name: "PUBLIC_URL", value: `https://${secrets.hostname}` },
                  {
                    name: "HYDRA_ISSUER",
                    value: `https://${secrets.authHostname}`,
                  },
                  {
                    name: "HYDRA_ADMIN_URL",
                    value: `http://${sameNamespaceDns("mcp-gateway-hydra-admin")}:4445`,
                  },
                  {
                    name: "MCP_REGISTRY",
                    value: mcpRegistry(conf.mcps, sameNamespaceDns),
                  },
                  { name: "DATABASE_URL", ...secretRef("gateway-db-url") },
                  { name: "TOKEN_ENC_KEY", ...secretRef("token-enc-key") },
                  {
                    name: "OIDC_CLIENT_ID",
                    value: pulumi.output(secrets.oidcClientId),
                  },
                  {
                    name: "OIDC_CLIENT_SECRET",
                    ...secretRef("oidc-client-secret"),
                  },
                ],
                readinessProbe: {
                  httpGet: { path: "/healthz", port: 8080 },
                  initialDelaySeconds: 5,
                  periodSeconds: 10,
                },
                resources: {
                  limits: conf.limits,
                  ...(conf.requests && { requests: conf.requests }),
                },
                // The image's own uid, 10001.
                securityContext: CONFINED,
              },
            ],
          },
        },
      },
    },
    // It signs in as a user that this makes.
    { dependsOn: [pgOwners], provider },
  );
  new k8s.core.v1.Service(
    "mcp-gateway-service",
    {
      metadata: { name: "mcp-gateway-service", namespace },
      spec: {
        selector: { app: "mcp-gateway" },
        ports: [{ port: 80, targetPort: 8080 }],
      },
    },
    opts,
  );

  // --- NetworkPolicies: lock sensitive internal pods to their callers ---
  // Backends trust the gateway-injected credential header and have no auth of
  // their own, so only the gateway may reach them.
  new k8s.networking.v1.NetworkPolicy(
    "mcp-gateway-backends-netpol",
    {
      metadata: { name: "mcp-gateway-backends", namespace },
      spec: {
        podSelector: { matchLabels: { "mcp-gateway/role": "backend" } },
        policyTypes: ["Ingress"],
        ingress: [
          { from: [{ podSelector: { matchLabels: { app: "mcp-gateway" } } }] },
        ],
      },
    },
    opts,
  );
  // Hydra's admin API authenticates nobody, so which pods can reach it is the
  // whole of its access control.
  new k8s.networking.v1.NetworkPolicy(
    "mcp-gateway-hydra-netpol",
    {
      metadata: { name: "mcp-gateway-hydra", namespace },
      spec: {
        podSelector: { matchLabels: { app: "mcp-gateway-hydra" } },
        policyTypes: ["Ingress"],
        ingress: hydraIngress(secrets.hydraCallers),
      },
    },
    opts,
  );

  return {
    routes: [{ service: "mcp-gateway", hostname: secrets.hostname }],
    oidc: {
      id: "mcp-gateway",
      name: "mcp-gateway",
      redirectUri: `https://${secrets.hostname}/auth/callback`,
    },
  } satisfies Deployed;
}
