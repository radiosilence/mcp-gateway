# Architecture

mcp-gateway is one binary: an OAuth resource server that proxies each
registered MCP with the caller's stored credentials injected, and a small web
UI where a person signs in and manages those credentials. The README explains
why the gateway exists and how it is deployed; this document describes how
the code is put together, and the web UI in detail, since it follows the
layout radiosilence's server-rendered apps share
([séanced's ARCHITECTURE.md](https://github.com/radiosilence/seanced/blob/main/ARCHITECTURE.md)
is the reference).

## The service

The [Hivemind example](docs/hivemind.yaml) uses the same credential
replacement as every other backend. The read token selects an owner database
on each request. A session identifier or playback cursor grants no access.
The dashboard calls the GraphQL endpoint directly for verification.

`main.rs` reads the configuration (`Config::from_env`), opens the store, and
serves one router: the web UI (`web::routes`), `/healthz`, the OAuth
protected-resource metadata (`well_known`) and, at `/{id}`, the proxy to each
MCP (`proxy`). Configuration rejects an MCP id that would shadow a route the
gateway serves itself.

- **Auth** for MCP clients is a bearer token Hydra issued, checked by
  introspection (`auth::hydra`). The web UI's session is a cookie naming a row
  in the store, established by an OIDC round trip through the same issuer
  (`auth::oidc`, `auth::routes`).
- **The store** (`store`) keeps sessions and each person's credentials per
  MCP, sealed with XChaCha20-Poly1305 and bound to their row (`crypto`). The
  ids that cookies hold for a session or a login in progress are signed over
  the row they name, so a row that something else wrote or changed is refused.
  Rows hold only a hash of those ids, and a login's OAuth `state` and PKCE
  verifier are derived from its id when needed, so reading a row gives nothing
  to sign in with.
- **Backend questions** (`backend`) are GraphQL asked of an MCP with the
  person's credentials, over plain HTTP or the MCP's `graphql` tool:
  whether the credentials work (`backend::verify`), a setting's choices
  (`backend::choices`), and telling the backend a setting changed
  (`backend::sync`). Replies are read into typed structs.

## The web UI

Server-rendered HTML, patched by [Datastar](https://data-star.dev). Markup
comes from askama templates and the components of
[koan-kit-web](https://github.com/radiosilence/koan/tree/main/koan-kit-web);
pages, addresses and what of a page is live are
[askamastar](https://github.com/radiosilence/askamastar)'s.

```
src/web.rs                         what stands around the routes, and the sign-in round trip
src/web/assets.rs                  the stylesheet and the typeface
src/web/asked.rs                   questions asked of backends, owned by the server
src/web/routes.rs                  the router, written by `sdo`
src/web/routes/__root.rs           what is around every route
src/web/routes/index.rs            `/`
src/web/routes/dashboard.rs        `/dashboard`
src/web/routes/dashboard/-panel.rs    one MCP's panel; saving and disconnecting
src/web/routes/dashboard/-badge.rs    its connection badge
src/web/routes/dashboard/-setting.rs  a setting and its choices; saving it
src/web/routes/logout.rs           signing out
src/web/escaping.rs                the escaping guard
src/web/tests.rs                   the dashboard as a browser asks for it
src/web/sign_in.rs                 signing in, with others in the database
src/web/fixture.rs                 what those three stand on
templates/__root/layout.html       the document every page extends
templates/<page>/page.html         each page
templates/dashboard/-<view>.html   what the dashboard is made of
styles/app.css                     the stylesheet's source, compiled to assets/app.css
```

What answers at an address is in the file named for it, by askamastar's
[file convention](https://docs.rs/askamastar/latest/askamastar/reference/index.html#files),
which is TanStack Router's. A file whose name begins with `-` is part of the
page whose folder it is in, and templates have the names of the files that draw
them. `sdo` writes `routes.rs` from the files: `mise run dev` at every change,
and `sdo routes` once. CI fails if it is not what the files say.

### The routes

`web::routes` puts the sign-in round trip and the assets beside the router that
`sdo` writes:

- **Pages**: `GET /` and `GET /dashboard`, each an `askamastar::Page`, sent,
  as everything in `routes/` is, with `Cache-Control: no-store`, so that nobody
  can go back to one after its owner has signed out.
- **Actions**: what a page posts to, each a handler in the file of what it
  changes, its address a struct beside it (`_panel::Save`, `_setting::Choose`),
  which is also what a template writes the address with. askamastar refuses a
  POST another site's page sent. All but signing out take the session through
  `FragmentSession`, which refuses a request Datastar did not send and answers
  401 rather than redirecting.
- **Sign-in**: `/login` and `/auth/callback`, rate limited per client address.
- **Assets**: the stylesheet under a fingerprinted address, Datastar
  from askamastar and the typeface from the kit.

### Pages

Every page implements `askamastar::Page`: its address, what it reads from the
request (any axum extractor), and the view it loads, or
the address to go to instead. Its template extends `__root/layout.html`, and one
drawing of it answers a browser and a link followed in place. Signing out
answers with a redirect that clears the cookie, after which the browser loads
the next page whole and nothing typed on this one is left. The issuer's session
outlives this one, so `/login` signs the same person in without asking: a page
asked for without a session leads to `/` instead, where signing in takes a
press. The link to
the sign-in is `rel="external"`, since `/login` leads to the issuer and writes
a row each time it is asked for.

The question and the flash are the browser's (`askamastar::keep`), so a page
followed in place leaves them alone.

### What is live

Nothing on the dashboard changes except by the person's own action, but for
what only a backend knows: whether the credentials work, and a setting's
choices. The page asks for those as it is loaded and does not wait. Each panel
is an askamastar part that follows the answers it waits for:

| Part | Key | Follows | Reads |
|---|---|---|---|
| `Panel` | the MCP, when its credentials were last saved, and which asking its answers are of | the badge's answer, and each setting's | the credentials stored for it: with all the others' as the page is loaded, by itself as an answer lands |

An answer has its panel read and drawn, and the badge or the setting that
differs is sent. So a slow backend holds neither the page nor the rest of the
dashboard.

An answer lands once, so a panel whose answers are here follows nothing, and a
page of such panels has no stream open. A question that is asked again makes
another panel by its key, which is followed anew. Before scripts have loaded, or without
them, the page shows what was known as it was drawn, "Checking…" for the rest.

The page and each panel look the session up as they are loaded, so an answer
that lands after somebody has signed out is not sent. What the page has read is
handed to its panels as it is loaded (`Reader::read`), so opening it is one
query for the session and one for all that is stored. A panel whose credentials
have been saved meanwhile, in another tab, cannot be loaded, so the page is in
its place.

### Backend questions

The page asks through `asked::Questions`, an `asked::Asked` per kind of
question, which asks once however many pages want the answer at the same
moment, on a task of its own so a page that is closed does not cancel it, and
remembers the answer for a minute.

A page that is loaded asks about a failure (a timeout, a backend that could not
say) again at once. One that has all of its answers is told that nothing on it
changes any more, so it is not loaded again and keeps them, however old, for as
long as somebody leaves it open.

Each replica remembers its own answers, so N replicas ask a question up to N
times a minute, and a refusal (a no-auth MCP's "backend signed out") can stand
for up to a minute after the backend recovers. A stream may reach another
replica than the page did. That one loads the page and asks for itself, so the
page is right there, and later. The key names everything the answer depends on,
the time the credentials were last saved included, so saving them is a new
question on every replica without anything being told to forget. A setting is
saved beside them and leaves that time alone (`store::Saving`), since neither
answer depends on it.

### Actions

An action changes something and answers with as little as it can:

- Saving the credential form and disconnecting lead to the page, which is loaded
  for it, and say what was done. The form of what has been saved since has
  another id: a field that keeps its own keeps what was typed in it, a secret
  included. A complaint (a required field left empty) is an error with why, so
  the form keeps what the person typed.
- Changing a setting only says how it went: the select already shows the choice,
  and nothing else on the panel differs for it.
- Disconnecting is asked first in the page's one `kit::Confirm`, which closes
  once the answer is there, and says inside it why it failed.

No action draws anything of the page.

The layout's flash region (`kit::Flash::region().failed(…).unreachable(…)
.sign_in("/login")`) shows what an action says and why one failed, and sends a
session that has ended to the sign-in. The page carries no script of its own.

### Templates and markup

Every view is a struct deriving `Template` with a file under `templates/`;
there are no inline template sources. One that is embedded in another is an
askamastar `#[view]`, which askama writes as markup, and escapes every other
value. Nothing builds markup with `format!`,
nothing calls `Html::trusted`, and no template uses `|safe`
(`assets::tests::no_template_opts_out_of_escaping`). A wrapper is a kit
component with a slot (`{% filter kit::wrap(…) %}`).

Datastar expressions are constants.

### Ids

What differs of a page is sent by the innermost element with an `id` around it,
so those are where something can differ:

| Where | Ids |
|---|---|
| Layout | `main`, `kept`, and the kit's `flash` |
| Dashboard | each MCP's panel `panel-<id>` (`Panel::id_of`), its badge `badge-<id>` (`Badge::id_of`), each setting `setting-<id>.<field>` (`Setting::id_of`), how to add it to a client `add-<id>.<client>` (`Connector::folded_id`) |

Each kind has its own prefix, and `.`, which no MCP or field id may hold, parts
an MCP from a field, so no two ids can meet. Tests check that every state drawn
carries its id, and the guard that no id appears twice on the dashboard. A field
the kit draws takes an id of its own (`credentials-<id>.<field>`,
`setting-<id>.<field>-field`), since the kit builds its label's and note's ids
from it, and the same form repeats once per MCP. A disclosure has one so that it
stays as the person left it when the page is loaded for an action elsewhere on
it.

### The kit

Every control, status, notice, flash, empty state, disclosure and question is
a koan-kit-web component; templates add layout utilities only. The stylesheet
is compiled from the kit's source in the crate `Cargo.lock` names (`mise run web:css`, through the `styles/kit` link `mise run kit` makes), so the markup and the
rules that draw it come from one release, and `kit-check` holds the templates
and code to the kit. What the kit cannot yet express is tracked on
radiosilence/koan#2365.

### The guard

`web::escaping` builds the real routes against a Postgres
(`TEST_DATABASE_URL`) and a fake backend it serves, fills every field the
person, the registry or a backend controls with markup-shaped text, and
requests every page (whole, in place and followed), signed in, through
`askama_datastar::escaping::send`. `askama_datastar::escaping::Guard`, told the
hostile text, the templates and the elements the kit writes, finds markup of the templates' own
escaped, text escaped twice, or text left as markup. Every action is asked
too, and draws nothing. A new page or field belongs in it. CI runs it against a
Postgres service; without a database it is skipped locally and refused in CI.
