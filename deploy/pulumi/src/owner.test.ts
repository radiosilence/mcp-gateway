import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

/**
 * `sql/owner.sql`, in the server that `TEST_DATABASE_URL` names as its
 * superuser. Skipped locally without one. It needs `psql`.
 */
const server = process.env.TEST_DATABASE_URL;
if (!server && process.env.CI)
  throw new Error("set TEST_DATABASE_URL to a Postgres");

const SCRIPT = fileURLToPath(new URL("../sql/owner.sql", import.meta.url));

describe.skipIf(!server)("owner.sql", () => {
  // Names of its own, so that it touches nothing else in the server.
  const [vault, hydra] = ["vault", "hydra"].map(
    (name) => `owner_test_${process.pid}_${name}`,
  ) as [string, string];

  /** The address of `database`, for the superuser unless told who. */
  const address = (database: string, user?: string, password?: string) => {
    const url = new URL(server!);
    url.pathname = `/${database}`;
    if (user) url.username = user;
    if (password) url.password = password;
    return url.href;
  };
  const psql = (url: string, args: string[], env = {}) =>
    execFileSync("psql", ["-XqAt", "-v", "ON_ERROR_STOP=1", "-d", url, ...args], {
      encoding: "utf8",
      stdio: "pipe",
      env: { ...process.env, ...env },
    }).trim();
  const ask = (url: string, sql: string) => psql(url, ["-c", sql]);
  const give = (database: string, password: string) =>
    psql(address(database), ["-f", SCRIPT], {
      OWNER: database,
      OWNER_PASSWORD: password,
    });

  // The layout from before: both made, and filled, by the superuser.
  beforeAll(() => {
    for (const database of [vault, hydra]) {
      ask(address("postgres"), `CREATE DATABASE ${database}`);
      ask(
        address(database),
        `CREATE TABLE clients (pk SERIAL PRIMARY KEY, name TEXT UNIQUE);
         CREATE TABLE grants (client INT REFERENCES clients ON DELETE CASCADE);
         INSERT INTO clients (name) VALUES ('kept'); INSERT INTO grants VALUES (1)`,
      );
      give(database, "first");
    }
  });
  afterAll(() => {
    for (const database of [vault, hydra]) {
      ask(address("postgres"), `DROP DATABASE IF EXISTS ${database}`);
      ask(address("postgres"), `DROP ROLE IF EXISTS ${database}`);
    }
  });

  it("keeps what is there, and lets the owner do all it did before", () => {
    for (const database of [vault, hydra]) {
      const own = address(database, database, "first");
      expect(ask(own, "SELECT name FROM clients, grants WHERE pk = client")).toBe("kept");
      // The sequence, a foreign key, a migration and a table of its own.
      ask(own, "INSERT INTO clients (name) VALUES ('new')");
      ask(own, "ALTER TABLE clients ADD COLUMN secret TEXT");
      ask(own, "CREATE TABLE later (id INT); DROP TABLE later");
      ask(own, "DELETE FROM clients WHERE name = 'new'");
    }
  });

  it("shuts each user out of the other's database, and out of the server", () => {
    for (const [user, other] of [
      [vault, hydra],
      [hydra, vault],
    ] as const) {
      expect(() => ask(address(other, user, "first"), "SELECT 1")).toThrow(
        /permission denied for database/,
      );
      const own = address(user, user, "first");
      expect(() => ask(own, `CREATE DATABASE ${user}_2`)).toThrow(/permission denied/);
      expect(() => ask(own, `ALTER ROLE ${other} PASSWORD 'x'`)).toThrow(/permission denied/);
      expect(() => ask(own, "COPY clients TO PROGRAM 'cat'")).toThrow(/permission denied/);
      const attributes =
        "rolsuper OR rolcreatedb OR rolcreaterole OR rolreplication OR rolbypassrls";
      expect(
        ask(own, `SELECT ${attributes} FROM pg_roles WHERE rolname = current_user`),
      ).toBe("f");
    }
  });

  // A backup reads as the superuser, and so does a version from before the users
  // when it is rolled back to.
  it("leaves the superuser as able as before", () => {
    for (const database of [vault, hydra])
      expect(ask(address(database), "SELECT count(*) FROM clients")).toBe("1");
  });

  it("run again, takes over what the superuser made since and the new password", () => {
    ask(address(vault), "CREATE TABLE sessions (id INT)");
    const before = address(vault, vault, "first");
    expect(() => ask(before, "SELECT * FROM sessions")).toThrow(/permission denied/);

    give(vault, "second");
    ask(address(vault, vault, "second"), "SELECT * FROM sessions");
    expect(() => ask(before, "SELECT 1")).toThrow(/password authentication failed/);
  });
});
