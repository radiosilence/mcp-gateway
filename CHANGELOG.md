# Changelog

## 0.24.0

### Changed

- **Hydra moves from 2.2.0 to 26.2.0; back up its database before deploying.** 2.2.0 dates from February 2024 and gets no further fixes. The update migrates Hydra's schema before the new version serves, and a migration that failed for good is run again by the next update, with the log of each attempt kept. Clients, consents, sessions and tokens carry over, and ID tokens are signed with the same RS256 keys; a sign-in under way while Hydra rolls over has to be started again. To go back, deploy the previous package version. Sign-in, clients and tokens work on the new schema, but signing out at Hydra fails until `DB_IGNORE_UNKNOWN_TABLE_COLUMNS=true` is set on it, and consents given on 26.2.0 are not found. Never use `hydra migrate sql down`, which deletes those consents and their refresh tokens. The component's README has the backup command and the steps.

## 0.23.3

### Security

- **Everyone signs in to the dashboard again once, and a session's row is believed only as the gateway wrote it.** Someone who could write to the database could add a session for another user, or change whose an existing one was, and use the dashboard as them. The id in the cookie is now signed over the user, login and expiry in its row, under a key derived from `TOKEN_ENC_KEY`, and the rows of a login in progress are treated the same way. During a rolling update a sign-in can fail or have to be repeated until every replica is on this version. Rolling back is safe.
- **The database no longer holds what a login in progress is finished with.** Someone who could read a login's row while a person was signing in to the dashboard could sign that person's browser in to an account of their own, or, reading Hydra's database as well, take the login over. The row now holds a hash of the id in the browser's cookie, and the OAuth `state` and PKCE verifier are derived from that id. A login that is refused is also dropped by the browser. One that is under way when the gateway is updated has to be started again.
- **The gateway and Hydra each have a Postgres user of their own, which cannot connect to the other's database.** Both signed in as the superuser, so a hole in Hydra opened the stored credentials, and one in the gateway could change whose an access token is. The Pulumi component moves an existing server over during the update, with no manual step, downtime or restart of Postgres: a Job hands each database to its user while the old pods go on working, and the services roll over once it has finished. Rolling back is safe. A dump taken before the update and restored after it needs the Job run again, as the component's README describes. The superuser `mcpgw` and its `postgres-password` are unchanged, so a backup that uses them goes on working.

### Internal

- **Cargo dependencies updated.** `tokio`.
- **Cargo dependencies updated.** `askamastar`.

## 0.23.2

### Internal

- **askamastar 0.11.0, koan-kit-web 0.33.0.** From 0.10.0, 0.32.1.

## 0.23.1

### Internal

- **askamastar 0.10.0, koan-kit-web 0.32.1.** From 0.9.0, 0.31.0.

## 0.23.0

### Added

- **The gateway can go on a Home Screen.** It has an icon of its own and opens without the browser around it, named MCP Gateway.

### Fixed

- **Requests over 2 MB reach the backend.** The gateway read each request into memory, up to 2 MB, before checking its token, so large inline attachments were refused. It now checks the token first and streams the body through; each backend sets its own limit.

## 0.22.7

### Changed

- **A list that changes order moves on the page.** Its rows are no longer sent again, so each keeps its focus, what is typed in it and what is open.

### Internal

- **mise asks GitHub for the releases of our own tools.** Its index of versions can be hours behind, which had CI run an `sdo` from before the one it needs.

## 0.22.6

### Internal

- **`mise run dev` shows each change in the open page.** It runs the gateway under `sdo dev`, with Postgres, Hydra and the backends in Docker. `POSTGRES_PORT` moves Postgres when something else has 5432.
- **Templates are formatted with askama-analyzer 0.9.0, and CI requires it.** The check was advisory until they were.
- **The web UI's code is laid out by address.** What answers at an address is in the file of `src/web/routes/` named for it, by the names of askamastar's file convention, and `sdo` writes the router from the files. askamastar is 0.7.0.

## 0.22.5

### Internal

- **askamastar 0.5.0 and koan-kit-web 0.31.0.** Nothing looks different. The kit's stylesheet had Safari work out the style of the whole page again at every change, which only a page of thousands of elements shows, and the dashboard has none.

## 0.22.4

### Fixed

- **Only a real wait is shown.** Every pressed link had the ensō over it at once, also where its page came straight away, which drew a quick page twice and made it look slower. The one in the top bar has it now where the page takes longer than a quarter of a second. Takes askamastar 0.3.5 and koan-kit-web 0.30.0.

## 0.22.3

### Fixed

- **A press that nothing answers says so, and is sent once.** Where the connection failed as credentials were saved, the form stopped turning and the page said nothing. Any other button was sent again and again. The first failure is said at once now, and what was typed stays. Takes askamastar 0.3.3 and koan-kit-web 0.29.1.

## 0.22.2

### Fixed

- **A pressed link shows that its page is on its way.** It fades under the finger, and the ensō turns over it until the page has come. On a slow connection nothing showed that a press had been taken. Takes askamastar 0.3.2 and koan-kit-web 0.29.0.

### Internal

- **Git hooks shared from repo-tools.** `hk.pkl` replaces `lefthook.yml` and amends the hooks every Rust repository uses, so a fix to them reaches this one without a pull request. Commits now set unstaged changes aside while formatting, and check staged workflows and scripts with actionlint and shellcheck. Run `mise run setup:hooks` to install them.

## 0.22.1

### Fixed

- **What is typed in the credentials form stays while they are saved in another window.** The form was replaced by the saved one and folded away, with what had been typed in it. It stays as it is now, and whoever saves last has it their way. After saving, "Edit credentials" stays open too, with its password field empty.

## 0.22.0

### Changed

- **The dashboard is told of a backend's answers as they come.** Each badge and each setting asked for itself as the page started. They now arrive over the page's one stream, each by itself, and a page with nothing left to learn has none open. A failure is asked about again when the page is opened or reloaded. Choosing a setting leaves the time at which the credentials were updated as it was.
- **A gateway that stops ends its open pages at once.** They wait for the next one and stay as they are meanwhile.

## 0.21.0

### Changed

- **The pages are served by askamastar.** Addresses are typed, so a form or a region cannot name a route that does not exist. Signing out loads the next page whole, leaving nothing that was typed, and the pages are no longer stored by the browser. Opening the dashboard without a session leads to the front page and no longer straight to the login, which would sign the last person in again without asking.

### Internal

- **Dependencies are updated.** Every crate moves to its newest compatible release that is at least three days old. `cargo audit` now runs on every push to `main`, and a release waits for it.

## 0.20.9

### Security

- **Only credentials bound to their row are opened.** The gateway no longer opens the format from before binding, which a person with write access to the database could plant in their own row. Such a row is ignored and its owner enters the credential again. Bare secrets from before an MCP could have several fields are converted at startup.

## 0.20.8

### Changed

- **koan-kit-web 0.22.0.** The dashboard and the sign-in page take the kit's current look: fields on a ground of their own with no outline, 16px of padding in a panel, and a top bar that blurs what scrolls beneath it. Each MCP on the dashboard is drawn by the kit's `Card` rather than by markup of the gateway's own.
- **Icons answer a press.** A control's icon moves as its verb means once it is let go, and stands still with reduced motion. A sheet's and a question's buttons are now in its head, in reach above long content (koan-kit-web 0.24).

### Internal

- **Pull requests run the checks and build nothing.** The release binaries and the container image are built on `main` alone, where they were already built again after every merge, so a pull request no longer holds the arm64 runners.

## 0.20.7

### Changed

- **The dashboard has a top bar, with the version under the name,** which stays in view as the page scrolls. The version was in the footer.

### Internal

- **Shared release tasks.** `changelog`, `release` and a new `unreleased` (what is waiting to be released; exit 1 when nothing is) come from radiosilence/repo-tools at a pinned commit, in place of copies that had drifted.
- **Shared tasks from repo-tools' main.** `changelog`, `unreleased`, `release`, `fmt`, `audit` and `setup:hooks` come from radiosilence/repo-tools as a whole directory, so new shared tasks arrive without a change here; a task of the same name here still wins.

## 0.20.6

### Internal

- **Cargo dependencies updated.** `cargo update` moves 10 crate(s) to their newest releases: `block-buffer`, `ctutils`, `getrandom`, `hyper`, `memchr`, `r-efi`, `serde_json`, `signal-hook-registry`, `simd_cesu8`, `sync_wrapper`.

## 0.20.5

### Security

- **TLS prefers post-quantum key exchange.** rustls moves to 0.23.48, which always offers the hybrid X25519MLKEM768 group first, so a TLS session with a server that supports it cannot be decrypted later by a quantum computer.

### Internal

- **Cargo dependencies updated.** `cargo update` moves 69 crate(s) to their newest releases: `allocator-api2`, `anyhow`, `async-compression`, `brotli`, `brotli-decompressor`, `bumpalo`, `byteorder`, `bytes`, `cc`, `compression-codecs`, `const-oid`, `crc32fast`, `ctutils`, `datastar`, `errno`, `find-msvc-tools`, `flate2`, `form_urlencoded`, `hashbrown`, `http`, `hyper`, `inout`, `ipnet`, `itoa`, `libredox`, `libsqlite3-sys`, `mime`, `mio`, `objc2-core-foundation`, `objc2-system-configuration`, `pin-project`, `pin-project-internal`, `pin-project-lite`, `rand`, `rand_pcg`, `regex-automata`, `regex-syntax`, `rustc-hash`, `rustls`, `rustls-pki-types`, `rustls-webpki`, `sha2`, `smallvec`, `sqlx`, `sqlx-core`, `sqlx-macros`, `sqlx-macros-core`, `sqlx-mysql`, `sqlx-postgres`, `sqlx-sqlite`, `syn`, `url`, `walkdir`, `webpki-root-certs`, `webpki-roots`, `winnow`, `zerocopy`, `zerocopy-derive`, `zeroize`, `zlib-rs`, `zstd`, `zstd-safe`, `zstd-sys`.

## 0.20.4

### Changed

- **mimalloc is the global allocator.** It is faster than musl's allocator under concurrent load and returns freed memory to the system.

## 0.20.3

### Fixed

- **The top bar lines up with the navigation beneath it.** koan-kit-web 0.11.4 pads it 16px at every width.

### Internal

- **séanced's name.** The documentation names séanced, slsk-mcp's new name, and links its repository at radiosilence/seanced.

## 0.20.2

### Changed

- **koan-kit-web 0.11.2.** Fields, selects and buttons share one height, so the copy fields' buttons line up with their boxes and the primary submit button no longer stands taller than the fields above it.

## 0.20.1

### Changed

- **koan-kit-web 0.8.1.** A failed request, a lost connection and an ended session are handled by the kit's flash region, so the page loads no script of its own; a setting loads and saves through the kit's `Field::loads` and `Form::live`.
- **koan-kit-web 0.9.** A configured MCP whose backend cannot confirm it is shown in the kit's neutral tone, the credentials' age is shown in the reader's own time zone and kept current, and a failed request is still reported after an earlier flash, which 0.8 stopped doing.
- **koan-kit-web 0.10.** The stylesheet is recompiled from the 0.10 kit, and the credentials' age is drawn by the template from the stored time.

## 0.20.0

### Changed

- **The dashboard is drawn by koan-kit-web's components, and laid out by page.** Every control, status, flash, disclosure and question is the kit's, and the stylesheet is compiled from the kit's own source, so the gateway no longer needs a GitHub Packages token or a Node build of its own. Disconnecting asks in the kit's dialog rather than the browser's, a change is reported as a flash, and a backend's answer about the credentials or a setting's choices is asked once and remembered for a minute rather than on every page load. The dashboard's internal routes are renamed (`/dashboard/{mcp}/credentials`, `/dashboard/{mcp}/disconnect`, `/dashboard/{mcp}/settings/{field}`) and signing out is a Datastar request; nothing outside the dashboard calls them. ARCHITECTURE.md describes the layout.

### Internal

- **askama-analyzer formats the templates.** `just fmt` runs its formatter, and CI runs `askama-analyzer fmt --check` as an advisory step until a later change formats the templates and makes it blocking. mise installs the latest release with its release-age wait off for this tool alone, since it is maintained alongside these projects and CI should run the release the editor runs.

## 0.19.0

### Changed

- **The web kit is `@radiosilence/koan-kit-web`.** The same kit as `@radiosilence/theme`, renamed and now published from the koan repository; `primary` buttons are filled with the accent.
- **askama_datastar 0.3.** The stylesheet, script and typeface are served under fingerprinted addresses and cached for good rather than revalidated, and the security headers come from the crate's `SecurityHeaders`, which sends `Referrer-Policy: same-origin` in place of `no-referrer`. A proxied backend's own security headers are dropped, so the gateway's apply to it as before. A test now checks every template escapes registry, user and backend text exactly once.

## 0.18.0

### Changed

- **Connect is the filled primary.** Each server's Connect or Save is the filled primary action, from the kit.

## 0.17.0

### Changed

- **Lighter panels and a filled primary.** Panels are the kit's lighter ground rather than hairline boxes, and the primary action is filled with the accent.

## 0.16.0

### Changed

- **The web UI is drawn with the kōan web kit.** The login page and dashboard use the shared kit from `@radiosilence/theme` 0.2.4: square hairline panels, the kit's fields and button weights, and status marks in place of rounded badges, so the gateway matches the other radiosilence web UIs. `mise run web-check` now runs kit-check over the templates.

## 0.15.0

### Changed

- **The accent is cyan.** The web UI's accent is the gateway's own cyan instead of the shared theme's green, which koan keeps.

## 0.14.2

### Changed

- **askama_datastar 0.1.2.** Fragment answers sent as `Html` vary on `Datastar-Request`, so a browser's cache keeps them apart from the page at the same address.

## 0.14.1

### Changed

- **Datastar 1.0.5, served on its own.** The dashboard's script imports Datastar from the copy the shared askama_datastar crate serves rather than bundling its own, so Datastar is cached for good at its own address and moves to new releases with the crate. It moves from 1.0.4 to 1.0.5.

## 0.14.0

### Security

- **Every deployed pod runs confined.** The Pulumi component runs each container under `runAsNonRoot` with no capabilities, no privilege escalation and the default seccomp profile.

### Changed

- **Backend images must not run as root.** The Pulumi component refuses a backend image that runs as root or names its user rather than its uid, so it fails at container creation. Rebuild it with a numeric non-root `USER`, or set the new `runAsUser` on the backend.

## 0.13.1

### Changed

- **The dashboard uses the shared theme.** Its colours, type scale and Geist Mono typeface come from `@radiosilence/theme`, the same tokens as koan, slsk-mcp and the jaritanet auth pages, in place of Tailwind's slate and indigo. It is dark by default and light when the device asks.

## 0.13.0

### Added

- **Fields can name an autocomplete token.** A credential field's `autocomplete` goes on its input, so password managers fill a card number or email as what it is; a secret with one renders as a plain input, since managers take any password input for a password.

## 0.12.1

### Changed

- **Compressed dashboard.** The dashboard's pages, fragments and assets are compressed with brotli, zstd or gzip, whichever the browser prefers; they were sent uncompressed. Proxied MCP traffic is passed through as before.

## 0.12.0

### Added

- **A `no_auth` MCP can declare `verify`.** The check runs with no credentials, so a backend holding its own account shows whether that account works, rather than always reading as connected.

### Changed

- **`public` is now `no_auth` in the registry (`noAuth` in the Pulumi schema).** It means the backend takes no credentials from the user, which reads wrongly as "open to anyone" when the gateway login still applies. Registries using `public` fail to load until renamed.

## 0.11.2

### Fixed

- **Postgres starts as its own user.** The image dropped root through `gosu`, whose setuid never returns on Ubuntu's 7.0.0-42 kernel, so postgres, and Hydra and the gateway behind it, never came up on nodes running it.

## 0.11.1

### Security

- **Dashboard requests to backends no longer follow redirects.** The client that verifies credentials and loads setting choices followed up to ten redirects, and reqwest strips only `Authorization`, `Cookie` and `Proxy-Authorization` when a redirect changes host, so a credential injected as any other header could be sent to whatever host a backend redirected to. The proxy already refused redirects; this client now does too.
- **Dashboard requests require Datastar's request header, and sign-out is a POST.** `SameSite=Lax` lets sibling subdomains submit forms with the session cookie; a cross-site form cannot set `Datastar-Request`, so requests without it are refused. Sign-out no longer happens on a GET that any page could trigger.
- **Everyone signs in to the dashboard again once, and stored secrets are bound to their rows.** Session ids are now stored as their SHA-256, so read access to the database no longer yields live sessions; existing sessions are dropped by migration. The cookies move to `__Host-session` and `__Host-oauth`, which a sibling subdomain cannot set or shadow, and the old names are cleared. Each sealed credential is now bound to its user and MCP, so one copied into another user's row no longer opens; credentials stored before this are resealed at startup, hourly and whenever they are read. Rolling back to an earlier version after this one has started leaves stored credentials unreadable, so roll forward instead.

### Changed

- **The dashboard login no longer asks for `offline_access`.** The gateway discarded the refresh token, so Hydra was minting and storing one per sign-in for nothing.
- **Registry ids are restricted to letters, digits, `-` and `_`, and must be unique.** MCP and field ids are written into URLs, element ids and Datastar expressions, where other characters need escaping that nothing applied. A duplicated MCP id used to leave the second entry unreachable; it now fails at startup, as does an id outside the new character set. A field may no longer be injected as a header the proxy manages itself (`Host`, `Content-Length`, hop-by-hop headers, `Cookie`, `Mcp-Session-Id`, `Mcp-Protocol-Version`), and two fields of one MCP may not share a header.
- **The dashboard's script is TypeScript bundled with Datastar 1.0.4, styled with Tailwind v4.** One embedded `app.js` replaces the separate Datastar and app scripts. Fragments come back as plain HTML rather than single-event SSE streams. Copy buttons are a Datastar action, and no template writes a value into a script expression. A failed dashboard request is no longer silent: an expired session goes to the login, and anything else shows a line at the top of the page.

### Fixed

- **Backend MCP replies are read by id and the stream is not waited out.** The dashboard took the first SSE event as the reply, so a backend that sent a notification first broke credential checks and setting choices, and it read the stream to the end, so one held open stalled the request until its 15-second timeout. It now reads until the reply to its own request arrives, negotiates protocol version 2025-06-18, and sends `MCP-Protocol-Version` on later requests.
- **Outages answer 503 instead of looking like bad credentials.** When Hydra could not answer an introspection the proxy returned the OAuth challenge, sending clients through sign-in again for an outage a new token could not fix; when the credential store failed it forwarded the request without credentials. Both now answer 503 with `Retry-After`. A database error on the dashboard no longer reads as being signed out, and the pool gives up after five seconds rather than thirty.
- **The dashboard says why a setting was not saved.** Datastar ignores the body of a non-200 response, so refusals such as saving a setting before connecting showed nothing; they now come back as the setting's status line. A template that fails to render answers 500 rather than an empty patch.

### Internal

- **`web/` is built with aube, rolldown and the Tailwind v4 CLI, and checked with tsc, oxlint and oxfmt.** `mise run web` rebuilds the committed assets and `mise run web-check` checks the sources; CI runs both for any change under `web/`, the templates or the toolchain files.
- **The Pulumi component builds against current Pulumi and zod.** Dev pins move to `@pulumi/kubernetes` 4.34.2, `@pulumi/pulumi` 3.273.0, `@pulumi/random` 4.21.4 and zod 4.6.7; the peer ranges are unchanged, so consumers are unaffected. TypeScript stays on 6, since `@pulumi/pulumi` declares support below 7.
- **Builds use the latest stable Rust.** mise installs `rust` at `latest`.

## 0.11.0

### Security

- **Tokens issued to other relying parties are refused.** A token is accepted only when its client is registered with the gateway's `PUBLIC_URL` as an audience, so an access token Hydra issued to another service of the same issuer can no longer reach a backend with the user's stored credentials. A token that names no client is refused as well. Clients registered before this release must have `PUBLIC_URL` added to their `audience`, or their tokens are refused.

## 0.10.0

### Security

- **Hydra admits only named callers.** A NetworkPolicy restricts Hydra's admin port to the gateway and `hydraCallers.admin`, and its public port to the gateway and `hydraCallers.public`; previously any pod could reach the unauthenticated admin API and accept a login as anyone. `createMcpGateway` now requires `hydraCallers`, and an empty label set in it throws. Hydra's readiness probe now runs over loopback inside the pod, so it does not depend on how the CNI treats node-originated traffic. The inert `SERVE_TLS_ALLOW_TERMINATION_FROM=0.0.0.0/0` is removed, since Hydra reads it only when it terminates TLS itself.
- **Only access tokens acting for a person are accepted.** The proxy refuses refresh tokens presented as bearer tokens, which Hydra's introspection reports as active and which would otherwise have stood in for an access token for their whole lifetime, and tokens whose subject is their own client ID, as Hydra issues for `client_credentials`. Both refusals are logged as warnings. Public MCPs refuse these tokens too, where they previously accepted any live token.
- **Credential writes no longer lose concurrent changes, and cookies stay out of the proxy.** Saving the credential form and the calendar picker at the same moment could drop one side's field, because each rewrote the whole set from its own read; the row is now locked for the read and write. Injected credential headers are marked sensitive so they are redacted from debug output and kept out of HTTP/2 compression tables, the gateway's session cookie is no longer forwarded to backends, and a backend's `Set-Cookie` is no longer relayed onto the gateway's origin.

### Fixed

- **Expired sessions, abandoned logins and backend MCP sessions no longer accumulate.** Expired rows are swept hourly and `/login` shares the callback's rate limit, since it writes a row for anyone who asks. Sessions the dashboard opens on a backend are ended on every exit path, including a failed handshake and a cancelled request. Each dashboard section also reads its credentials in one query rather than two.
- **Proxied MCP streams are no longer cut at 15 seconds.** The proxy shared the 15-second client used for one-shot calls, and that timeout covers the response body, so SSE streams and slow tool calls were dropped mid-response. It now has its own client with a connect timeout and a five-minute idle timeout per read.
- **SIGTERM stops the gateway.** It runs as PID 1 with no handler, which the kernel treats as ignoring the signal, so every stop waited for SIGKILL. It now drains for five seconds and exits; open SSE streams are closed rather than waited on, since they never finish by themselves.

## 0.9.6

### Security

- Update tokio and other packages for security

### Internal

- **Workflows are linted.** The `Actionlint` job in `ci-cd.yml` runs actionlint, with shellcheck over every `run` script, on each change, and `just check` runs it locally.

## 0.9.5

### Internal

- **A release run is no longer cancelled while it waits to move the image tag.** A concurrency group holds one pending job and cancels it when another queues, so release runs now wait in a group of their own.

## 0.9.4

### Security

- **Dependencies updated for RustSec advisories.** Fixes quinn-proto (RUSTSEC-2026-0338 to 0342), rustls (RUSTSEC-2026-0285/0346/0348/0349), rustls-webpki (RUSTSEC-2026-0382), webpki-root-certs (RUSTSEC-2026-0383) and webpki-roots (RUSTSEC-2026-0381).

### Internal

- **Release script recuts a stale branch.** `scripts/release.sh` deletes a release branch whose PR was closed or merged, locally and on origin, and cuts it again from origin/main; a branch with an open PR still stops it.
- **One CI/CD pipeline gated by `Checks`.** CI jobs run only for the domains a change touches, and `Checks` is the one required status. The static binaries are built once on pinned runners and copied into the image, which CD retags rather than rebuilds; `main` and `sha-<short>` now move only on commits that change the image.

## 0.9.3

### Internal

- **Releases are cut from a release PR.** `just release` or the Release workflow bumps the crate, the Pulumi package and `APP_VERSION` together and turns `changelog.d/` fragments into the version's section, which becomes the GitHub release notes; CHANGELOG.md is generated and checked in CI.

## 0.9.2

### Fixed

- **Each MCP is its own protected resource.** The 401 challenge for `/{id}`
  names `/.well-known/oauth-protected-resource/{id}`, whose `resource` is
  `{public_url}/{id}`. Clients that check the metadata's `resource` against
  the URL they connected to (RFC 9728 §3.3) rejected the gateway-wide
  document and never reached the authorization server. The gateway-wide
  document is still served for clients that look there.

## 0.9.1

### Added

- **Backends deployed elsewhere.** An MCP entry may give `url` instead of
  `image`, and the gateway routes to it without deploying anything. For
  backends whose pod needs what a generic backend deployment cannot give it —
  a particular node, host volumes, a host port — such as a Soulseek client
  sharing a music library. Whoever deploys that pod owns its Service and its
  NetworkPolicy; the gateway's backend policy selects only the pods it
  deploys.

## 0.9.0

### Changed

- **htmx replaced by Datastar, which is what mariastew uses.** One front-end
  model across the estate rather than two, and one set of traps learned once.

  Every fragment endpoint now answers with a `datastar-patch-elements` SSE
  event rather than bare HTML — the same `elements`-prefixed payload mariastew
  sends, so the two repositories mean the same thing by a patch. The client
  morphs by element id, which is the real shape of the change: htmx targeted by
  relation (`closest section`, `next [data-status]`) so markup only had to be
  *positioned* right, where now it has to be *named* right. Every patchable
  thing carries an id.

  `data-init` is the lazy-load trigger, not `data-on-load` — Datastar has no
  `load` plugin at all. Getting that wrong is not an error: the attribute
  matches nothing and the control renders, looks correct and does nothing.
  `every_datastar_attribute_is_one_datastar_matches` reads the plugin names out
  of the vendored bundle and refuses any attribute that names none of them.

  A form keeps its native validation: `data-on:submit` on a `<form>` prevents
  the default itself and runs `checkValidity` before posting, so `required`
  still means something.

### Security

- **`script-src` now allows `unsafe-eval`.** Datastar compiles each `data-*`
  expression with `Function()`, so without it no attribute on the page does
  anything; serving the bundle ourselves does not change that, because eval is
  about turning strings into code rather than about where the file came from.

  `script-src 'self'` still refuses script from anywhere else, so nothing new
  can be *loaded*. What it costs is that a `data-*` attribute built from an
  unescaped value would be executable and the policy would no longer be what
  stopped it — and this page renders backend-supplied strings, including the
  error text of a failed lookup. Askama escapes by default and nothing here
  opts out; `no_template_opts_out_of_escaping` is the control that had this as
  a backstop and now stands on its own.

  The policy is otherwise unchanged, and is now shared verbatim with mariastew.

## 0.8.6

### Changed

- **Spacing across a service's card.** A caption sat 4px under its heading and
  a label 4px above its control, which is close enough to touching to read as
  one thing. An open disclosure had 16px under its content and 10px above it,
  so everything sat high in the box. What you can *do* to a connection — edit
  the credentials, disconnect — is now set apart from what it *is*, and grouped
  rather than evenly spaced with it.

### Added

- **`mise run preview`.** Renders the dashboard to a static file from fixtures
  covering every state a section has, so how it looks can be checked without
  standing up Hydra and the login provider. htmx is dropped along with the
  stylesheet link, which is what keeps the skeleton a skeleton and the badge
  pending — the two states hardest to catch in the act, and the reason the
  loading field went so long looking like an empty one.

## 0.8.5

### Changed

- **A setting still loading looks like a skeleton rather than an empty field.**
  The placeholder was the same control with its text made transparent, so a
  backend that was merely slow was indistinguishable from a setting with
  nothing chosen — two very different things to tell someone. It is now a
  filled bar in the same box, which reads as "not here yet".

  `field_control` split into `field_box` and the surface each state paints on
  it. The box is still shared, because a class on the placeholder and not on
  the control is what moved the page the last time these drifted; the surfaces
  are stated separately because two `bg-*` utilities on one element is a coin
  toss — equal specificity, so whichever Tailwind emits last wins.

## 0.8.4

### Added

- **The build serving the page, in the footer of both of them.** `Cargo.toml`'s
  version is what a release is here, so it is the same string the image tag and
  the GitHub release carry — and neither of those is visible from a browser.
  "Which build am I looking at" is the first question a dashboard behaving oddly
  raises, and answering it previously meant `kubectl` against the deployment.

  On the login page too, because that is the page in front of you when the
  dashboard is the thing that won't load.

## 0.8.3

### Fixed

- **The dashboard waited on every backend before it rendered anything.** A page
  load spent 600ms on a settings prefetch and then ran one credential check per
  configured MCP, sequentially, each bounded only by the HTTP client's 15s
  timeout. Against the live deployment that was 1.0–1.6s to first byte where
  `/healthz` answered in 75ms, and two unresponsive backends could have held the
  page open for half a minute.

  Nothing that has to ask somebody else runs during a render now. `McpView::build`
  reads this gateway's own Postgres and returns; a setting's choices load over
  htmx as they already did, and the connection badge does the same through a new
  `/dashboard/{mcp}/status`. Only an MCP with a `verify` block and a stored
  credential shows a pending pill — every other badge is a fact about our own
  database and still arrives settled in the first response.

  The prefetch is deleted rather than retuned. Its own logs said `missed=1 of=1`
  on every request: it had never once beaten its budget, so what it bought was
  600ms and then the same htmx fetch afterwards.

  The failure mode worth knowing about is that the answer renders from the same
  template as the question — a settled badge that kept its URL would carry
  another `hx-trigger="load"` and refetch itself for as long as the tab stayed
  open. That is what clearing `status_url` in `checked()` prevents, and there is
  a test on it.

## 0.8.2

### Added

- **`node`, pinning Hydra and Postgres to one machine.** Every OAuth step is a
  database round trip, so the two belong together — and nothing was making that
  happen. An unconstrained pod goes wherever has the most unrequested capacity,
  which on a mixed cluster is usually the machine you least want it on: in the
  deployment this was found in, Hydra had drifted onto a laptop on a residential
  line while its Postgres stayed on the VPS, so every login crossed a home
  broadband link twice.

  Worse than slow, it was fragile: that link going down took sign-in out for
  every service in the estate, including ones running nowhere near it.

  Left unset the scheduler still chooses, which is the old behaviour — but the
  dynamically-provisioned volume then anchors Postgres wherever it first landed
  while Hydra stays free to drift away from it. Set it.

## 0.8.1

### Fixed

- **The published package contained no code.** `0.8.0`'s tarball held
  `package.json` and the README and nothing else: the chart is built in the
  `Chart` job and published from another, on another runner, and nothing
  carried `dist/` between them. `prepublishOnly` now builds as part of
  `npm publish`, so the tarball cannot come from a tree that was never
  compiled — and CI checks what `npm pack` would actually ship rather than
  what the build left behind, which is the check that would have caught it.

## 0.8.0

### Added

- **A Pulumi component, published from this repo as
  `@radiosilence/mcp-gateway-pulumi`.** The topology `docker-compose.yml`
  describes, translated for Kubernetes: the gateway, Hydra, Postgres, and one
  Deployment and Service per backend MCP. It carries no hostname, no credential
  and no list of MCPs — those still belong to the deployment that instantiates
  it, which is the same split `DEPLOY.md` already described for compose.

  It lived in the deployment until now, which made every consumer of this
  gateway reimplement how to stand it up, and meant a change to the gateway and
  a change to how it is deployed landed in different repositories with nothing
  tying them together. The package version is the crate version for that reason:
  pinning `@radiosilence/mcp-gateway-pulumi@0.8.0` says exactly which gateway
  you get, and CI refuses a release where the two disagree.

  The chart publishes only after the image it pins is in the registry, for the
  same reason the GitHub release is cut last.

## 0.7.1

### Changed

- **Fastmail declares three credential fields instead of one token.** Mail runs
  on an API token, but contacts go over CardDAV — a separate protocol that
  rejects API tokens — so a token-only registry entry could never reach them,
  and the backend reported contacts as permanently unconfigured however the user
  filled the form in. The username and app password are `required: false`:
  without them mail works and contact search doesn't, which
  [`fastmail-cli`](https://github.com/radiosilence/fastmail-cli) reports as
  `session { carddavConfigured }` rather than failing a query halfway through
  one.

  No migration. The shorthand normalised to a field with id `token`, which is
  what the entry now declares explicitly, under the same `X-Fastmail-Token`
  header — stored credentials keep working and connected users stay connected.
  Registry-only: `fields` needed no gateway change, and `credential_header`
  remains for backends with a single secret.

## 0.7.0

This gateway stopped being Hydra's login provider and became an ordinary client
of it. Read the whole entry before deploying: it does not start on the old
configuration, and it cannot be rolled back past the migration without a
re-login.

### Changed

- **The dashboard signs you in through the issuer, not through GitHub.**
  `/login` now starts an authorization-code flow with PKCE against
  `HYDRA_ISSUER` and reads the identity out of the ID token. Which upstream
  vouches for a person, and who is allowed in at all, is the login provider's
  business — nothing here changes when either answer does.
- **`GH_CLIENT_ID`, `GH_CLIENT_SECRET` and `GH_ALLOWED` are gone**, replaced by
  `OIDC_CLIENT_ID` and `OIDC_CLIENT_SECRET`. A missing one is a refusal to
  start rather than a login that fails later. There is no GitHub OAuth app any
  more.
- **The allowlist is not duplicated here.** A token issues only to somebody the
  provider admitted, so arriving with a valid code *is* the check. A second copy
  was a second thing to keep in step and a second way to lock somebody out.
- `HYDRA_ADMIN_URL` is now used for token introspection only.
- The callback moved from `/auth/github/callback` to `/auth/callback`.

### Removed

- `GET /auth/login` and `GET /auth/consent` — the challenges Hydra used to
  delegate here. It delegates them elsewhere now, so these were unreachable.
- `POST /register` — the DCR proxy. Hydra advertises the provider's
  registration endpoint, so nothing discovered this one.
- `HydraAdmin::accept_login`, `get_consent` and `accept_consent`, whose only
  callers were the above.

### Migration

`0004_relying_party.sql` swaps `oauth_flows.login_challenge` for a PKCE
`verifier` and clears the table. Logins in flight at the moment of deploy are
lost, which costs a retry — the rows are one-shot and expire in ten minutes
anyway. Existing dashboard sessions are untouched: the `sessions` table did not
change, and only how a session is created did.

## 0.6.0

Released 2026-08-07.

Every dependency moved to its current release. Most of that is invisible, but
two changes below alter runtime behaviour — read those before deploying.

### Changed

- **`reqwest` 0.12 → 0.13 changes where TLS trust comes from.** 0.13 drops the
  compiled-in Mozilla root store entirely; its `rustls` feature now pulls
  `rustls-platform-verifier`, which reads the *system* trust store. The
  published image already ships a CA bundle for exactly this reason, so it is
  unaffected — but the bare binary now needs `/etc/ssl/certs/ca-certificates.crt`
  (or the platform equivalent) on any host that runs it, and will fail to build
  a client without one. `rustls-tls` was also renamed to `rustls`.
- **`sqlx` 0.8 → 0.9, moved from `tls-rustls-ring` to `tls-rustls-aws-lc-rs`.**
  reqwest's `rustls` feature hard-selects the aws-lc-rs provider, and two
  rustls crypto providers in one binary is how you get a process with no
  unambiguous default. Matching sqlx to it keeps exactly one.
- **`askama` 0.12 → 0.16 makes `{% call %}` a block**, so every macro call now
  carries a matching `{% endcall %}`. Rendered output was diffed against 0.12
  across every template branch and is byte-for-byte identical.
- **`rand` 0.8 → 0.10.** The `RngCore` trait is gone (the old `Rng` extension
  trait took its name); token generation uses `rand::fill` instead.
- **`chacha20poly1305` 0.10 → 0.11** (aead 0.6): nonces come from the `Generate`
  trait, and `Array::from_slice` is deprecated in favour of `TryFrom`. Two
  panics became errors as a result — a `TOKEN_ENC_KEY` of the wrong length and a
  stored blob with a malformed nonce are now reported, not a crash.
- `axum` 0.8.9, `tower-http` 0.6 → 0.7, `base64` 0.22 → 0.23, and the rest of
  the tree to current.

## 0.5.4

Released 2026-07-26.

### Changed

- **LTO and codegen-units tuned for gateway workload.** Fat LTO with a single
  codegen unit was the slowest possible build configuration, serializing
  whole-program optimization across the whole dependency tree. The gateway is
  I/O-bound — it proxies HTTP and talks to Postgres — and gains nothing
  measurable from that cost. Thin LTO with 16 codegen units instead.

## 0.5.3

Released 2026-07-26.

### Changed

- **Image is now a single-stage `scratch` copy, not a `debian:bookworm-slim`
  build.** CI compiles the static musl binary and the Dockerfile only copies
  it in, plus the CA bundle `reqwest`/`rustls-platform-verifier` need for the
  outbound HTTPS calls this gateway makes (Hydra, GitHub OAuth, proxied MCP
  backends) — sourced from `gcr.io/distroless/static`, since there is no
  package manager to install `ca-certificates` with anymore. No templates,
  assets or migrations to copy in: they're embedded at compile time already.
  Aligns with the same change already shipped in nano-web, tfl-mcp,
  mainlynorfolk-mcp and caldav-cli.
- CI restructured to match: one `build-image` job compiles the musl binary
  and builds the image on the same runner per architecture (matrix
  amd64/arm64), always building on PRs and only pushing on `main`. This
  repo ships no binary artifacts, so there is no `build-binaries` job and
  nothing is attached to the GitHub release — the image remains the only
  deliverable. Published tag scheme (`main`, `sha-<short>`, `vX.Y.Z`/`vX.Y`/
  `vX`, `latest`) is unchanged.

## 0.5.2

Released 2026-07-26.

### Fixed

- **A secret could never be shown as set.** The stored values were only fetched
  when an MCP had at least one visible field, because until now they were only
  needed to prefill one. Every MCP holding nothing but secrets — Fastmail, TfL —
  therefore rendered as though nothing were stored, which is precisely the case
  the marker exists for.

- **A backend that declares no check now reads as connected.** It was showing
  "configured", which implies a doubt there are no grounds for: nothing was
  asked, so nothing came back unanswered. TfL authenticates nothing and a key
  there only raises a rate limit, so there is nothing to be unsure about. A
  declared check that could not be completed still reads as configured, because
  that one genuinely is unknown.

- **A failed lookup is a sentence, not a clipped dropdown.** The reason came
  back inside a `<select>`, which cannot wrap, so it was cut off mid-word — and
  offering a control to choose from when there is nothing to choose is its own
  small lie.

- A check that cannot be completed now says so in the log. It returned unknown
  silently, which is unhelpful precisely when something is wrong.

## 0.5.1

Released 2026-07-26.

### Fixed

- **Only secrets are marked as set.** A visible field shows its own value, so
  saying it was set stated the same thing twice. A password box looks identical
  either way, which is the case worth answering.

## 0.5.0

Released 2026-07-26.

### Added

- **The dashboard says what it knows, not what it hopes.** "Connected" meant a
  credential was stored, which is a different claim from it working — a revoked
  token looked identical to a good one until something failed. An MCP can now
  declare a `verify` query, and the badge distinguishes not configured, stored
  but unconfirmed, confirmed, and refused.

  Both reporting styles are supported, because backends disagree: one that
  raises on bad auth needs only a query, one that answers calmly with a status
  names the values that mean working and refused. **An error is never treated as
  a rejection.** A server being unreachable says nothing about a password, and
  sending someone to rotate a working credential is worse than admitting
  ignorance — so anything unrecognised is unknown.

- **Fields say whether they hold anything.** A secret is never rendered back, so
  a set password and an empty one looked the same. They no longer do.

## 0.4.1

Released 2026-07-26.

### Fixed

- **Half the options timing was never actually added.** 0.3.1 said both the
  prefetch and the endpoint that serves what it misses were timed. Only the
  prefetch ever was — the edit adding the second one silently matched nothing,
  and compiling and passing tests does not notice an edit that did nothing. So
  the half that measures a slow backend, which was the reason for any of it, was
  missing. It is there now.

### Changed

- **One fetch behind both paths.** Asking a backend for a setting's choices —
  credentials, the query, reading the answer, working out which is stored — was
  written once for the page's prefetch and again for the endpoint htmx calls.
  They render the same control, so asking different questions was only ever a
  matter of time.

- **One definition of the status line.** The page rendered an empty one and a
  save replaced it, from two pieces of markup that had already drifted once.

## 0.4.0

Released 2026-07-26.

### Changed

- **Saving and disconnecting no longer reload the page.** Both post over htmx
  and are answered with the section they changed, so the badge, the timestamp
  and the settings all update together — and a wrong password corrected in the
  form immediately shows the choices the new one can see, which previously took
  a round trip through a redirect.

  The section became a template of its own for this, rendered by the page and
  again on its own, so the two cannot describe the same MCP differently. What a
  mutation wants to say is carried on the section rather than in a flash
  parameter, which no longer has a page load to survive.

- **Disconnect confirms via `hx-confirm`.** The handler that did it listened for
  form submission, and htmx binds that on the element — it would have fired the
  request before the confirmation ran. Worth stating plainly because it would
  have looked fine and quietly stopped asking.

### Internal

- Being signed in is an extractor rather than four hand-written guards. The
  failure mode for a fifth handler that forgot one is an unauthenticated
  endpoint on a credential vault, which is not a thing to leave to memory. Two
  of them, because a browser wants the login page and an htmx fragment wants an
  error — a redirect there would be followed and swapped into the page.
- `dashboard.rs` was 890 lines doing three jobs; it is now handlers, the view
  and its constructor, and the options fetching, with each module's tests beside
  the code they cover.

## 0.3.1

Released 2026-07-26.

### Added

- **Timing on both halves of the options fetch.** The 600ms render budget was a
  guess, and a guess with nothing measuring it stays one — worse, it failed
  quietly, since a page that came up short looked no different to one with
  nothing to fetch.

  Whatever beats the budget is logged as it arrives; whatever misses is timed by
  the endpoint that then serves it, which has to fetch the thing anyway. Both
  halves are covered without keeping abandoned work alive purely to measure it,
  and a render that came up short reports how many of how many. Enough to tell
  a budget that is too tight from a backend that is simply slow.

## 0.3.0

Released 2026-07-26.

### Changed

- **The page arrives complete.** Settings whose choices come from a backend are
  fetched while the dashboard renders — all of them at once, with a 600ms budget
  — so a connected account shows its real dropdown immediately rather than a
  placeholder that fills in. Anything that misses the budget still loads over
  htmx afterwards, which is also what happens when a backend is refusing, so the
  slow path is the same path rather than a second one that only runs when
  something is wrong.

  The budget is the point: these are network calls to somebody else's server on
  the way to rendering, and the dashboard is what you would use to fix the
  credential that is making them slow. It waits a little for a nicer page and
  never waits long.

- **One definition of a form control.** The placeholder, the control that
  replaces it and the credential inputs all carried the same class list written
  out three times, which is how they came to disagree: a class added to one and
  not the others changed the box model and the swap moved the page. They share a
  macro now.

- **"updated 3 hours ago" instead of a timestamp.** The exact time was rendered
  as RFC 3339 and rewritten by script into the reader's locale, which meant an
  ISO string visibly sitting there until that ran. No request header carries a
  timezone — `Accept-Language` gives a locale, nothing gives a zone — so the
  server cannot format an exact local time at all, and elapsed time sidesteps
  the question. The precise value stays on the element for anything that wants
  it, and there is no longer any script involved.

## 0.2.1

Released 2026-07-26.

### Fixed

- **A settings dropdown flashed a raw identifier before it resolved.** An
  option is keyed by its id rather than its label, because labels are not
  guaranteed unique, so a stored value showed as a bare identifier for as long
  as the choices took to arrive.

  It is a skeleton now: a `<select>` carrying the control's own classes, pulsing
  with no text and no arrow, replaced outright once the choices land. The same
  element and the same classes as the thing that replaces it, so the two cannot
  differ in height and nothing reflows. Rendering it as the initial state rather
  than styling a request-in-flight class also means it is a skeleton from first
  paint rather than from whenever the request starts, which is the gap it exists
  to cover.

## 0.2.0

Released 2026-07-26.

### Changed

- **The settings dropdown is htmx rather than hand-written fetch code.** The
  server already owned the markup and already parsed the backend's reply, so the
  script was doing the one part that did not need to be in a browser: deciding
  which choices to offer, which to mark as the account's own, and which to
  preselect. That now happens in Rust beside the parsing it depends on, and is
  tested. `assets/app.js` drops from 73 lines to 29 — what is left is clipboard
  and locale formatting, which are browser APIs and belong there.

  The two endpoints behind it return HTML fragments instead of JSON, so they are
  now specific to this page. That is the trade: they were reusable and are not
  any more, in exchange for the shaping being somewhere it can be read and
  tested.

- **htmx 4.0.0-beta6 is vendored and imported as a module.** Vendored for the
  same reason as the stylesheet — a CDN script on this page can read credentials
  as they are typed, and our own policy would block it anyway. Imported rather
  than script-tagged so there is one entry point and no global; by absolute path
  rather than by name, because a bare specifier needs an import map and those
  are inline script the policy also refuses.

  A beta deliberately: v4 keeps every attribute this uses (`hx-patch`,
  `hx-target` with `find`/`next`, the `change` default on a select, a select's
  value in the request), so the choice is between a beta and porting later. What
  it does *not* keep is the v2 response-header protocol — `HX-Retarget`,
  `HX-Reswap`, `HX-Redirect` and the rest are gone — which is why nothing here
  depends on one.

  No `hx-on:` attributes anywhere: those build functions at runtime, which the
  policy refuses, and quietly adding `unsafe-eval` to make one work would undo
  most of what it is for.

## 0.1.2

Released 2026-07-26.

### Security

- **The dashboard no longer loads anything from a CDN.** It pulled Tailwind from
  `cdn.tailwindcss.com` — a third-party script with full DOM access, on pages
  behind the login of a service that holds credentials and into which they are
  typed in plaintext. A compromise of that CDN could read them as they were
  entered. The stylesheet is now generated at build time and embedded in the
  binary along with the script, so the page fetches nothing but itself.
- **A Content-Security-Policy, now that one is possible.** `default-src 'self'`
  with no `unsafe-inline` anywhere, plus `frame-ancestors 'none'`, `base-uri
  'none'`, `object-src 'none'`, `nosniff` and `Referrer-Policy: no-referrer`. It
  would have been unenforceable while the page pulled a CDN script and carried
  an inline handler, which is why it lands with them rather than after.
- **The one inline event handler is gone**, moved to a `data-confirm` attribute.
  It interpolated a registry name into a JavaScript string literal, so a name
  containing a quote could break out of it. Removing it also leaves no inline
  script on the page, which is what a strict Content-Security-Policy needs.

## 0.1.1

Released 2026-07-26.

### Fixed

- **The dashboard printed a raw Rust timestamp.** "updated 2026-07-24
  12:03:46.848403 +00:00:00" was `OffsetDateTime`'s `Display`, which is a debug
  format that happened to reach a user. The server now emits RFC 3339 into a
  `<time datetime>` and the browser renders it in the viewer's own locale and
  timezone; without scripting it degrades to the RFC 3339 string, which is at
  least a date a human can read.
- **An MCP needing no credentials claimed to have some.** A public entry was
  rendered as "Credentials set · updated ." — the trailing full stop being an
  empty timestamp — because having nothing to store counts as being connected.
  It now says so plainly.

### Changed

- **This repo no longer deploys anything.** CI used to bump an image tag in the
  deployment that runs the gateway, which meant holding a write credential for
  someone else's repository — the implementation reaching into an instance.
  Deployments now watch releases and decide when to move.

## 0.1.0

Released 2026-07-26.

First release. The gateway ran unversioned until now, deployed by commit sha, so
this entry describes the shape it arrived at rather than replaying how it got
there.

### Added

- **One OAuth login in front of many MCP servers.** Claude reaches
  `https://<host>/<id>` for each MCP; the gateway is the OAuth resource server,
  introspects the bearer at Hydra, looks up that user's credential for that MCP,
  and reverse-proxies to a backend pod with the secret injected as a header.
  Backends hold no auth of their own and link no gateway code — the alternative
  was every MCP server growing its own OAuth, which is the same work N times.
- **A registry that is configuration, not code.** `MCP_REGISTRY` carries the
  whole registry as a YAML (or JSON) document: which MCPs exist, what each is
  called, and what it needs from the user. Adding one is an entry, not a deploy
  of new code, and the gateway ships no registry of its own — it belongs to
  whoever runs it.
- **Credentials that are not all bearer tokens.** An MCP declares
  `credential_header` for the one-token case or `fields` for anything else;
  CalDAV needs a username, an app password and a server URL, each injected into
  its own header. Fields can be optional, carry defaults, and be marked
  non-secret so the dashboard shows them for editing.
- **Public MCPs.** `public: true` fronts something that needs no credentials at
  all, and shows no connect form. Opt-in rather than inferred from an absent
  credential block, because declaring none is far more often a typo than a
  decision.
- **Settings sourced from the backend.** A field can carry an `options_query`,
  run against the backend's own GraphQL endpoint with the user's credentials, so
  the dashboard offers a real list — your actual calendars — instead of asking
  you to paste an identifier. A matching `sync_mutation` tells the backend what
  was picked, best-effort: the gateway's stored value is what the proxy injects
  and stays authoritative if the backend refuses.
- **A dashboard** to connect, edit and disconnect each MCP, with per-client
  instructions for Claude and Claude Code.

### Security

- **Login allowlist** (`GH_ALLOWED`). Dynamic client registration is public
  because Claude requires it and consent is auto-granted, so the allowlist is
  the thing standing between a stranger who registered a client and a token.
- **Opaque access tokens**, introspected per request. No JWT reaches a client
  and tokens are revocable at Hydra.
- **Envelope encryption at rest** (XChaCha20-Poly1305). Stored credentials are
  ciphertext; `TOKEN_ENC_KEY` is the only thing that opens them, and plaintext
  never lands in the database.
- **Server-side sessions.** Cookies carry an opaque id and nothing else, so no
  state is forgeable by a client and a session dies when its row does.
- Registry ids that would shadow a gateway route are rejected at startup, as are
  header names that could not be sent — both would otherwise fail deep in the
  proxy at request time.
