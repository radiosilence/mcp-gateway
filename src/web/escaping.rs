//! Every page, whole, in place and followed, drawn with markup-shaped text in
//! every field the person, the registry or a backend controls: the login, an
//! MCP's name, a field's label and hint, a stored value, a setting's choices, a
//! backend's error. Each answer must carry that text escaped exactly once, and
//! no markup of the templates' or the kit's own may come out escaped: that is a
//! fragment spliced in as text, which shows a page of raw HTML.
//!
//! An action draws nothing. What it says is words, which the page only ever
//! sets as text.
//!
//! It runs against a real Postgres, named by `TEST_DATABASE_URL`, and a fake
//! backend it serves itself. CI provides the database; without one it is
//! skipped locally and refused in CI.

use askama_datastar::escaping::{Guard, escaped, get, send};
use axum::http::StatusCode;
use serde_json::json;

use super::fixture::{WAIT, backend, database, signed_in, state};
use crate::config::Mcp;
use crate::store::{CredentialSet, Saving};

/// Text shaped like markup, with every character escaping changes.
const HOSTILE: &str = r#"<em>hostile "q" & 'x'</em>"#;

/// An MCP with every kind of field, one that is not connected yet, and one
/// that takes no credentials, each named with markup.
fn registry(graphql: &str) -> Vec<Mcp> {
    serde_json::from_value(json!([
        {
            "id": "hostile", "name": HOSTILE, "backend": "http://127.0.0.1:9/mcp",
            "graphql": graphql,
            "verify": {"query": "{ viewer { status } }", "path": "viewer.status", "ok": "CONNECTED"},
            "fields": [
                {"id": "username", "label": HOSTILE, "header": "X-User", "secret": false, "hint": HOSTILE},
                {"id": "password", "label": HOSTILE, "header": "X-Pass"},
                {"id": "calendar", "label": HOSTILE, "header": "X-Cal", "secret": false,
                 "required": false, "options_query": "{ options { value label } }",
                 "sync_mutation": "mutation($value: String!) { set(value: $value) { success error } }"},
                {"id": "broken", "label": HOSTILE, "header": "X-Broken", "secret": false,
                 "required": false, "options_query": "{ broken: options { value } }"},
            ],
        },
        {
            "id": "fresh", "name": HOSTILE, "backend": "http://127.0.0.1:9/mcp",
            "key_help_url": "https://example.test/keys?for=<em>",
            "fields": [{"id": "token", "label": HOSTILE, "header": "X-Token", "hint": HOSTILE}],
        },
        {"id": "open", "name": HOSTILE, "backend": "http://127.0.0.1:9/mcp", "no_auth": true},
    ]))
    .unwrap()
}

#[tokio::test]
async fn every_answer_escapes_what_others_control_exactly_once() {
    let Some(database_url) = database() else {
        return;
    };
    let s = state(&database_url, registry(&backend(HOSTILE).await)).await;
    // A subject of its own, so runs against one database do not meet.
    let sub = format!("guard-{}", std::process::id());
    let session = s.store.create_session(&sub, HOSTILE, 600).await.unwrap();
    let mcp = s.config.mcp("hostile").unwrap().clone();
    s.store
        .update_credentials(&sub, &mcp.id, Saving::Credentials, |_| {
            Ok::<_, ()>(CredentialSet::from(
                ["username", "password", "calendar"].map(|f| (f.to_string(), HOSTILE.to_string())),
            ))
        })
        .await
        .unwrap()
        .unwrap();

    let router = super::routes().with_state(s);
    let guard = Guard::new(&[HOSTILE])
        .templates(concat!(env!("CARGO_MANIFEST_DIR"), "/templates"))
        .unwrap()
        // What the kit's components write.
        .elements([
            "a", "article", "button", "details", "dialog", "div", "form", "header", "input",
            "label", "option", "p", "section", "select", "small", "span", "strong", "summary",
            "svg",
        ]);
    let shown = escaped(HOSTILE);
    let mut found = Vec::new();
    let mut check = |what: &str, status: StatusCode, answer: &str, shows: bool| {
        if !status.is_success() {
            found.push(format!("{what}: {status}"));
        }
        found.extend(
            guard
                .problems(answer)
                .iter()
                .map(|p| format!("{what}: {p}")),
        );
        if shows && !answer.contains(&shown) {
            found.push(format!("{what}: the hostile text is missing"));
        }
    };

    for in_place in [false, true] {
        let (status, answer) = get(&router, "/", in_place, WAIT).await;
        check(&format!("/ in place {in_place}"), status, &answer, false);
        let request = signed_in("GET", "/dashboard", &session, in_place, None);
        let (status, answer) = send(&router, request, WAIT).await;
        check(
            &format!("/dashboard in place {in_place}"),
            status,
            &answer,
            true,
        );
    }
    // The page as it is followed, and the parts of it that the answers settle.
    let mut request = signed_in("GET", "/dashboard", &session, true, None);
    let seen = "another".parse().unwrap();
    request.headers_mut().insert("last-event-id", seen);
    let (status, answer) = send(&router, request, WAIT).await;
    check("/dashboard followed", status, &answer, true);
    // The dashboard again, now that the backend's answers stand and are drawn
    // by the page itself.
    let request = signed_in("GET", "/dashboard", &session, false, None);
    let (status, answer) = send(&router, request, WAIT).await;
    check("/dashboard answered", status, &answer, true);
    // A repeated id sends a patch, or a label's description, to the wrong
    // element.
    let mut ids = std::collections::HashSet::new();
    let mut repeated = Vec::new();
    for id in answer
        .split(" id=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
    {
        if !ids.insert(id) {
            repeated.push(format!("/dashboard: the id {id:?} is on two elements"));
        }
    }

    found.extend(repeated);
    assert!(found.is_empty(), "{}", found.join("\n"));

    let hostile = url::form_urlencoded::byte_serialize(HOSTILE.as_bytes()).collect::<String>();
    for (action, body) in [
        (
            "/dashboard/hostile/credentials",
            format!("username={hostile}&password="),
        ),
        (
            "/dashboard/hostile/settings/calendar",
            "value=plain".to_string(),
        ),
        ("/dashboard/fresh/credentials", "token=".to_string()),
        ("/dashboard/hostile/disconnect", String::new()),
    ] {
        let request = signed_in("POST", action, &session, true, Some(body));
        let (status, answer) = send(&router, request, WAIT).await;
        assert!(status.is_success(), "{action}: {status} {answer}");
        assert!(!answer.contains("elements"), "{action} draws: {answer}");
    }
}
