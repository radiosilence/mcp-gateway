# `@radiosilence/mcp-gateway-pulumi`

Stands this repository's gateway up in Kubernetes: the gateway itself, the Ory
Hydra it delegates OAuth to, the Postgres holding both their state, and one
Deployment and Service per backend MCP.

```ts
import { createMcpGateway } from "@radiosilence/mcp-gateway-pulumi";

const { routes, oidc } = createMcpGateway(
  provider,
  namespace,
  {
    replicas: 2,
    limits: { cpu: "250m", memory: "256Mi" },
    mcps: [
      { id: "tfl", name: "TfL", image: "ghcr.io/…", port: 8080, path: "/mcp" },
    ],
  },
  {
    hostname: "mcp.example.com",
    authHostname: "auth.example.com",
    oidcClientId: "mcp-gateway",
    oidcClientSecret: someSecret,
    hydraCallers: {
      admin: [{ app: "auth" }],
      public: [{ "app.kubernetes.io/name": "traefik" }],
    },
  },
);
```

## Who may reach Hydra

Hydra's admin API authenticates nobody: a pod that can reach it can accept a
login as any user or register a client. A NetworkPolicy therefore admits only
the pods named in `hydraCallers`, which must be in the same namespace. `admin`
is the login and consent provider Hydra delegates to; `public` is the ingress
and any relying party that exchanges codes with Hydra directly. The gateway is
admitted to both. The callers are arguments because their labels belong to the
deployment, and a caller left out loses sign-in rather than failing a preview.
An empty label set throws, because it would select every pod.

Hydra's readiness probe runs inside its pod over loopback, so it does not depend
on the CNI admitting node-originated traffic past the policy.

## The databases and their users

One Postgres holds two databases, `mcp_gateway` and `hydra`. Each belongs to a
user of the same name, which cannot connect to the other: a hole in Hydra must
not open the stored credentials, and one in the gateway must not let it decide
whose an access token is. Neither user can make roles or databases, or run
programs on the server.

The Job `mcp-gateway-postgres-owners-<hash>` makes the users and gives them their
databases, by running `sql/owner.sql` in each as the superuser, `mcpgw`. The
gateway and Hydra wait for it. The hash is of the script and the two passwords, so
a change to either runs it again.

`mcpgw` is for the Job and for whatever looks after the server, such as a backup.
Its password is `postgres-password` in the Secret `mcp-gateway-secrets`, and no
service is given it.

### A server from before the users

Up to 0.23.2 both services signed in as `mcpgw`, which owned everything. An update
moves such a server over by itself. Postgres is not restarted and no data is
copied: the Job changes who owns each table, one at a time, while the old pods go
on working as `mcpgw`, and only then do the gateway and Hydra roll over to their
own users.

If the Job cannot finish, the update stops there with the old pods still serving.
It waits ten seconds for a table that a long query or a running `pg_dump` holds,
then tries again in a new pod, six times in all. The log of the last pod says what
stopped it, and the next update runs a failed Job again.

To roll back, deploy the version before. It signs in as `mcpgw`, which can use the
tables whoever owns them, and leaves the users unused. Updating again gives them
new passwords and whatever tables were made meanwhile.

### Restoring a dump

A dump records who owned each table.

- One taken since the users restores as it is, into a server that has them. On an
  empty server, run the Job first.
- One taken before gives the tables back to `mcpgw`, and the gateway fails with
  `permission denied` until the Job has run again.

The Job runs once. This runs a copy of it:

```sh
kubectl get jobs -n <namespace> -o json |
  jq '.items | map(select(.metadata.name | startswith("mcp-gateway-postgres-owners"))) | first
    | {apiVersion: "batch/v1", kind: "Job", metadata: {generateName: "postgres-owners-again-"}, spec}
    | del(.spec.selector) | .spec.template.metadata = {labels: {app: "mcp-gateway-postgres-owners"}}' |
  kubectl create -n <namespace> -f -
```

## Moving Hydra to another version

The pin is `UNTRACKED.hydra` in `src/versions.ts`. A new one replaces the
migration Job, and Hydra rolls over once the Job has finished. If the Job fails,
the update stops with the old Hydra still serving. The log of its last pod says
why, and the next update runs it again. A sign-in under way while Hydra rolls over
fails and has to be started again; sessions, consents, clients and tokens carry
over.

Back up Hydra's database first. The dump holds client secret hashes, addresses
and the encrypted signing keys, so keep it private and delete it afterwards:

```sh
umask 077
kubectl exec -n <namespace> deployment/mcp-gateway-postgres -- \
  pg_dump -U hydra -Fc hydra > hydra.dump
```

The `hydra` user exists from 0.23.3. On a server that still runs an earlier
version, use `-U mcpgw`.

To go back, deploy the package version before. On the schema 26.2.0 leaves, Hydra
2.2.0 signs people in, revokes what a subject holds, and accepts the clients,
tokens and login sessions made meanwhile. Two things do not work:

- **Ending a login session.** Signing out at `/oauth2/sessions/logout`, ending a
  session by its `sid`, and a login accepted with `remember: false` in a browser
  that has a remembered one all fail, because 2.2.0 refuses table columns it does
  not know. The same is true of the old Hydra from the migration until it is
  replaced. This makes it ignore them:

  ```sh
  kubectl set env -n <namespace> deployment/mcp-gateway-hydra \
    DB_IGNORE_UNKNOWN_TABLE_COLUMNS=true
  ```

- **Consents given on 26.2.0.** 2.2.0 does not find them. They are missing from its
  list, and an identity provider that skips its screen for a remembered consent
  asks again. The tokens issued under them still work.

Test the same for any other pair of versions.

**Never go back with `hydra migrate sql down`.** From 26.2.0 it deletes every
consent recorded since the upgrade, and with each one the refresh tokens issued
under it.

The dump is for a damaged database. Restoring it loses whatever happened since,
so every client whose refresh token has rotated has to sign in again. With the
package version that made the dump deployed:

```sh
kubectl scale -n <namespace> deployment/mcp-gateway-hydra --replicas=0
kubectl wait -n <namespace> --for=delete pod --timeout=2m \
  -l 'app=mcp-gateway-hydra,!batch.kubernetes.io/job-name'
kubectl exec -n <namespace> deployment/mcp-gateway-postgres -- \
  psql -U hydra -d hydra -v ON_ERROR_STOP=1 -1 \
  -c 'DROP SCHEMA public CASCADE' -c 'CREATE SCHEMA public'
kubectl exec -i -n <namespace> deployment/mcp-gateway-postgres -- \
  pg_restore -U hydra -d hydra --no-owner --exit-on-error --single-transaction < hydra.dump
kubectl scale -n <namespace> deployment/mcp-gateway-hydra --replicas=1
```

## Every pod is confined

Each container runs under `runAsNonRoot` with every capability dropped, no
privilege escalation and the runtime's default seccomp profile. Everything here
is reachable from the internet, directly or one hop behind the gateway, and none
of it needs more.

That constrains backend images. `runAsNonRoot` refuses an image that would run
as root, and cannot verify one whose `USER` is a name, so a backend's image
must declare a numeric non-root `USER`. For an image that does not, set
`runAsUser` on the backend, plus `runAsGroup` when the user's primary group has
a different number. An image that breaks the rule fails at container
creation (`CreateContainerConfigError`), and the deploy waits on a rollout that
cannot finish.

## What it does not do

It has no address, no credentials and no opinion about what it fronts. Hostnames,
secrets and the list of MCPs belong to the deployment that instantiates this, and
are passed in — the same split `DEPLOY.md` describes for the compose file.

It also states no scheduling policy. `limits` is a ceiling you choose; `requests`
is left to you, because how much of a ceiling to reserve depends on what else
shares the node. Omit it and Kubernetes defaults the request to the limit.

What comes back is where the gateway now stands and the OAuth client it needs
registered — including its redirect URI, built from the hostname it was told to
publish at, so the allowlist entry cannot name somewhere the service is not.

## Peer dependencies

`@pulumi/pulumi`, `@pulumi/kubernetes`, `@pulumi/random` and `zod` are peers.
A Pulumi program must have exactly one copy of each; two would be two engines,
two provider registries, and two mutually unassignable sets of Zod types.

## Versioning

The package version is the crate version. They are one project and always ship
together, so one number is honest where two would only invite them to disagree
— pinning `@radiosilence/mcp-gateway-pulumi@0.8.2` says exactly which gateway
you get, and CI refuses a release where `Cargo.toml`, `package.json` and
`src/versions.ts` disagree.

## Installing

Published to GitHub Packages, which requires authentication even for public
packages. Consumers need a `read:packages` token:

```
# .npmrc
@radiosilence:registry=https://npm.pkg.github.com
//npm.pkg.github.com/:_authToken=${NODE_AUTH_TOKEN}
```

In Actions, `secrets.GITHUB_TOKEN` is enough.
