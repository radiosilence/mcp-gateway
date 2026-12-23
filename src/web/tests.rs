//! The dashboard as a browser asks for it, against a real Postgres.

use std::time::{Duration, Instant};

use askama_datastar::escaping::send;
use axum::http::{StatusCode, header};
use serde_json::json;
use tower::ServiceExt as _;

use super::fixture::{WAIT, backend, database, signed_in, state};
use crate::auth::cookie::SESSION_COOKIE;
use crate::config::Mcp;
use crate::state::AppState;
use crate::store::CredentialSet;

/// Whoever sits down next finds neither the session nor the page it was used on.
#[tokio::test]
async fn signing_out_ends_the_session_and_no_page_is_stored() {
    let Some(database_url) = database() else {
        return;
    };
    let s = state(&database_url, Vec::new()).await;
    let session = s
        .store
        .create_session("signs-out", "somebody", 600)
        .await
        .unwrap();
    let router = super::routes().with_state(s);
    let ask = async |method: &str, address: &str, from: &str| {
        let mut request = signed_in(method, address, &session, false, None);
        request
            .headers_mut()
            .insert("sec-fetch-site", from.parse().unwrap());
        router.clone().oneshot(request).await.unwrap()
    };

    let page = ask("GET", "/dashboard", "same-origin").await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");

    let refused = ask("POST", "/logout", "cross-site").await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let page = ask("GET", "/dashboard", "same-origin").await;
    assert_eq!(
        page.status(),
        StatusCode::OK,
        "another site signed them out"
    );

    let left = ask("POST", "/logout", "same-origin").await;
    assert_eq!(left.status(), StatusCode::SEE_OTHER);
    assert_eq!(left.headers()[header::LOCATION], "/");
    let cookie = left.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.starts_with(SESSION_COOKIE), "{cookie}");

    let page = ask("GET", "/dashboard", "same-origin").await;
    // The login would sign them in again without asking.
    assert_eq!(page.headers()[header::LOCATION], "/");
}

/// What opening the dashboard costs, and then each answer of a backend's,
/// apart from asking it.
///
/// `cargo test --release costs -- --ignored --nocapture`
#[tokio::test]
#[ignore = "a measurement, which asserts nothing"]
async fn what_the_dashboard_costs() {
    const TIMES: usize = 40;
    let Some(database_url) = database() else {
        return;
    };
    let s = state(&database_url, registry(6, &backend("home").await)).await;
    let session = s.store.create_session("costs", "pat", 600).await.unwrap();
    let router = super::routes().with_state(s.clone());
    let regions: Vec<String> = (0..6)
        .flat_map(|n| {
            [
                format!("/dashboard/mcp-{n}/status"),
                format!("/dashboard/mcp-{n}/settings/calendar"),
            ]
        })
        .collect();
    let (mut pages, mut answers) = (Vec::new(), Vec::new());
    let (mut page_size, mut answer_size) = (0, 0);
    for _ in 0..TIMES {
        for mcp in &s.config.mcps {
            connect(&s, "costs", &mcp.id).await;
        }
        let request = signed_in("GET", "/dashboard", &session, false, None);
        let began = Instant::now();
        let (_, page) = send(&router, request, WAIT).await;
        pages.push(began.elapsed());
        page_size = page.len();
        for region in &regions {
            let ask = || signed_in("GET", region, &session, true, None);
            send(&router, ask(), WAIT).await;
            let began = Instant::now();
            let (_, answer) = send(&router, ask(), WAIT).await;
            answers.push(began.elapsed());
            answer_size += answer.len();
        }
    }
    let answer_size = answer_size / answers.len();
    println!("the page: {page_size} B in {:?}", median(pages));
    println!(
        "each of {} answers: {answer_size} B in {:?}",
        regions.len(),
        median(answers)
    );
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

/// `count` MCPs, each with credentials to verify and a setting to choose.
fn registry(count: usize, graphql: &str) -> Vec<Mcp> {
    let mcp = |n: usize| {
        serde_json::from_value(json!({
            "id": format!("mcp-{n}"), "name": format!("MCP {n}"),
            "backend": "http://127.0.0.1:9/mcp", "graphql": graphql,
            "verify": {"query": "{ viewer { status } }", "path": "viewer.status", "ok": "CONNECTED"},
            "fields": [
                {"id": "username", "label": "Username", "header": "X-User", "secret": false},
                {"id": "password", "label": "Password", "header": "X-Pass"},
                {"id": "calendar", "label": "Calendar", "header": "X-Cal", "secret": false,
                 "required": false, "options_query": "{ options { value label } }"},
            ],
        }))
        .unwrap()
    };
    (0..count).map(mcp).collect()
}

/// Has `sub` store credentials for `mcp`.
async fn connect(s: &AppState, sub: &str, mcp: &str) {
    let values = ["username", "password"].map(|f| (f.to_string(), "secret".to_string()));
    let stored = s
        .store
        .update_credentials(sub, mcp, |_| Ok::<_, ()>(CredentialSet::from(values)))
        .await;
    stored.unwrap().unwrap();
}
