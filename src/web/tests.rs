//! The dashboard as a browser asks for it, against a real Postgres.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use askama_datastar::escaping::send;
use axum::body::{Body, BodyDataStream};
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use axum::routing::post;
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::StreamExt as _;
use serde_json::json;
use tokio::sync::oneshot;
use tower::ServiceExt as _;

use super::asked::Saved;
use super::fixture::{WAIT, backend, database, serve, signed_in, state};
use crate::auth::cookie::{OAUTH_COOKIE, SESSION_COOKIE};
use crate::backend::verify::Verified;
use crate::config::Mcp;
use crate::state::AppState;
use crate::store::{CredentialSet, Saving};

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

/// From the login to the dashboard, through an issuer that vouches for anyone.
#[tokio::test]
async fn signing_in_leads_to_the_dashboard() {
    let Some(database_url) = database() else {
        return;
    };
    let claims = json!({"sub": "github:1", "preferred_username": "pat"}).to_string();
    let answer = json!({"id_token": format!("e30.{}.", URL_SAFE_NO_PAD.encode(claims))});
    let token = Router::new().route("/oauth2/token", post(async move || Json(answer)));
    let mut s = state(&database_url, Vec::new()).await;
    Arc::get_mut(&mut s.config).unwrap().hydra_issuer =
        serve(token).await.trim_end_matches("/graphql").into();
    let router = super::routes().with_state(s);
    let ask = async |address: &str, cookie: &str| {
        let request = Request::builder()
            .uri(address)
            // What the rate limit counts by.
            .header("x-forwarded-for", "203.0.113.1")
            .header(header::COOKIE, cookie);
        let request = request.body(Body::empty()).unwrap();
        router.clone().oneshot(request).await.unwrap()
    };
    let cookie = |answer: &Response, name: &str| {
        let mut set = answer.headers().get_all(header::SET_COOKIE).iter();
        let set = set.find(|c| c.to_str().unwrap().starts_with(&format!("{name}=")));
        let set = set.expect("no such cookie").to_str().unwrap();
        set.split(';').next().unwrap().to_string()
    };

    let login = ask("/login", "").await;
    assert_eq!(login.status(), StatusCode::FOUND);
    let issuer = login.headers()[header::LOCATION].to_str().unwrap();
    let issuer = url::Url::parse(issuer).unwrap();
    let (_, csrf) = issuer.query_pairs().find(|(k, _)| k == "state").unwrap();
    let flow = cookie(&login, OAUTH_COOKIE);

    let callback = ask(&format!("/auth/callback?code=code&state={csrf}"), &flow).await;
    assert_eq!(callback.status(), StatusCode::FOUND);
    assert_eq!(callback.headers()[header::LOCATION], "/dashboard");

    let page = ask("/dashboard", &cookie(&callback, SESSION_COOKIE)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let page = axum::body::to_bytes(page.into_body(), usize::MAX).await;
    assert!(String::from_utf8_lossy(&page.unwrap()).contains(">pat</span>"));
}

/// The stream a page opens that was last sent the version `seen`.
async fn follow(router: &Router, session: &str, seen: &str) -> Response {
    let mut request = signed_in("GET", "/dashboard", session, true, None);
    let seen = seen.parse().unwrap();
    request.headers_mut().insert("last-event-id", seen);
    router.clone().oneshot(request).await.unwrap()
}

/// What a stream sends next, or nothing once it has ended.
async fn next(stream: &mut BodyDataStream) -> Option<String> {
    let mut sent = String::new();
    while !sent.contains("\nid: ") {
        let chunk = tokio::time::timeout(WAIT, stream.next()).await;
        let chunk = chunk.expect("neither sent anything nor ended")?.unwrap();
        sent.push_str(std::str::from_utf8(&chunk).unwrap());
    }
    Some(sent)
}

/// The dashboard as `session` opens it.
async fn page(router: &Router, session: &str) -> String {
    let request = signed_in("GET", "/dashboard", session, false, None);
    send(router, request, WAIT).await.1
}

/// Has the badge of `mcp` asked for already, and answered with what this is
/// sent.
async fn hold(s: &AppState, sub: &str, mcp: &str) -> oneshot::Sender<Verified> {
    let stored = s.store.get_credentials_with_meta(sub, mcp).await.unwrap();
    let (answer, answered) = oneshot::channel();
    let saved = Saved {
        sub: sub.into(),
        mcp: mcp.into(),
        at: stored.map(|(_, meta)| meta.updated_at),
    };
    let verdicts = &s.questions.verdicts;
    verdicts.ask(saved, || async { answered.await.unwrap() });
    answer
}

/// A backend that never answers.
async fn silent() -> String {
    serve(Router::new().route("/graphql", post(std::future::pending::<()>))).await
}

#[tokio::test]
async fn an_answer_is_sent_as_its_badge_alone() {
    let Some(database_url) = database() else {
        return;
    };
    let s = state(&database_url, registry(6, &silent().await)).await;
    let session = s.store.create_session("alone", "pat", 600).await.unwrap();
    let mut held = Vec::new();
    for mcp in &s.config.mcps {
        connect(&s, "alone", &mcp.id).await;
        held.push(hold(&s, "alone", &mcp.id).await);
    }
    let router = super::routes().with_state(s);
    assert_eq!(
        page(&router, &session).await.matches("Checking…").count(),
        6
    );

    let mut stream = follow(&router, &session, "")
        .await
        .into_body()
        .into_data_stream();
    next(&mut stream).await.expect("the page");
    held.remove(3).send(Verified::Yes).unwrap();
    let sent = next(&mut stream).await.expect("the badge");
    assert!(sent.contains("Connected"), "{sent}");
    assert_eq!(sent.matches(" id=\"").count(), 1, "{sent}");
    assert!(sent.contains(r#" id="badge-mcp-3""#), "{sent}");
}

/// Nothing is left to say on a page whose questions are answered, so it is
/// neither followed nor asked for again.
#[tokio::test]
async fn a_page_is_followed_until_its_answers_are_here() {
    let Some(database_url) = database() else {
        return;
    };
    let mut mcps = registry(2, &silent().await);
    for mcp in &mut mcps {
        mcp.fields.retain(|field| field.options_query.is_none());
    }
    let s = state(&database_url, mcps).await;
    let session = s.store.create_session("until", "pat", 600).await.unwrap();
    let mut held = Vec::new();
    for mcp in &s.config.mcps {
        connect(&s, "until", &mcp.id).await;
        held.push(hold(&s, "until", &mcp.id).await);
    }
    let router = super::routes().with_state(s);
    let mut stream = follow(&router, &session, "")
        .await
        .into_body()
        .into_data_stream();
    next(&mut stream).await.expect("the page");
    for answer in held {
        answer.send(Verified::Rejected).unwrap();
        let sent = next(&mut stream).await.expect("the badge");
        assert!(sent.contains("Credentials rejected"), "{sent}");
    }
    assert_eq!(next(&mut stream).await, None);

    let settled = page(&router, &session).await;
    assert_eq!(settled.matches("Credentials rejected").count(), 2);
    assert!(!settled.contains("data-live"), "{settled}");
}

/// Every page that is opened asks a backend that failed again. One that has its
/// answers is told that it is over, or it would connect again and ask for as long
/// as the backend fails.
#[tokio::test]
async fn a_failure_is_asked_again_only_by_a_page_that_is_opened() {
    let Some(database_url) = database() else {
        return;
    };
    let asked = Arc::new(AtomicUsize::new(0));
    let times = asked.clone();
    let fails = post(move || async move {
        times.fetch_add(1, Ordering::SeqCst);
        StatusCode::BAD_GATEWAY
    });
    let graphql = serve(Router::new().route("/graphql", fails)).await;
    let s = state(&database_url, registry(1, &graphql)).await;
    connect(&s, "fails", "mcp-0").await;
    let session = s.store.create_session("fails", "pat", 600).await.unwrap();
    let router = super::routes().with_state(s);
    for opened in 1..=2 {
        let answer = follow(&router, &session, "").await;
        let sent = axum::body::to_bytes(answer.into_body(), usize::MAX);
        let sent = tokio::time::timeout(WAIT, sent).await.expect("it ends");
        let sent = String::from_utf8(sent.unwrap().to_vec()).unwrap();
        assert!(
            sent.contains("Configured") && sent.contains("502"),
            "{sent}"
        );
        assert!(sent.contains("event: datastar-over"), "{sent}");
        // Its badge, and its setting's choices.
        assert_eq!(asked.load(Ordering::SeqCst), 2 * opened);
    }
}

/// Each replica keeps its own answers, so the one a page's stream reaches asks
/// for those that the one it was loaded from has.
#[tokio::test]
async fn a_page_followed_on_another_replica_comes_right() {
    let Some(database_url) = database() else {
        return;
    };
    let mcps = registry(1, &backend("home").await);
    let one = state(&database_url, mcps.clone()).await;
    let other = state(&database_url, mcps).await;
    connect(&one, "replicas", "mcp-0").await;
    let session = one
        .store
        .create_session("replicas", "pat", 600)
        .await
        .unwrap();
    let (one, other) = (
        super::routes().with_state(one),
        super::routes().with_state(other),
    );
    page(&one, &session).await;
    let answer = follow(&other, &session, "").await;
    let sent = axum::body::to_bytes(answer.into_body(), usize::MAX);
    let sent = tokio::time::timeout(WAIT, sent).await.expect("it ends");
    let sent = String::from_utf8(sent.unwrap().to_vec()).unwrap();
    assert!(sent.contains("Checking…"), "{sent}");
    assert!(
        sent.contains("Connected") && sent.contains("account default"),
        "{sent}"
    );
}

/// A setting is saved beside the credentials, so what was asked with those is
/// not asked again, and their form is the one that somebody may be typing in.
#[tokio::test]
async fn a_setting_that_is_saved_leaves_its_panel_as_it_was() {
    let Some(database_url) = database() else {
        return;
    };
    let s = state(&database_url, registry(1, &backend("home").await)).await;
    connect(&s, "chooses", "mcp-0").await;
    let session = s.store.create_session("chooses", "pat", 600).await.unwrap();
    let router = super::routes().with_state(s);
    let followed = follow(&router, &session, "").await.into_body();
    let followed = axum::body::to_bytes(followed, usize::MAX);
    let followed = tokio::time::timeout(WAIT, followed).await;
    followed.expect("the answers land").unwrap();
    let form = |page: &str| {
        let at = page.find(r#"id="credentials-mcp-0"#).expect("the form");
        page[at..].split('"').nth(1).unwrap().to_string()
    };
    let before = page(&router, &session).await;
    assert!(before.contains("Connected"), "{before}");
    let choose = "/dashboard/mcp-0/settings/calendar";
    let request = signed_in("POST", choose, &session, true, Some("value=plain".into()));
    let (status, said) = send(&router, request, WAIT).await;
    assert!(
        status.is_success() && said.contains("Calendar saved"),
        "{said}"
    );
    let after = page(&router, &session).await;
    assert!(!after.contains("Checking…"), "{after}");
    assert_eq!(form(&after), form(&before));
}

/// Another page that opens asks about a failure again. One that is open and is
/// loaded whole meanwhile is told of what comes of it.
#[tokio::test]
async fn what_is_asked_again_is_followed_anew() {
    let Some(database_url) = database() else {
        return;
    };
    let mut mcps = registry(2, &silent().await);
    for mcp in &mut mcps {
        mcp.fields.retain(|field| field.options_query.is_none());
    }
    let s = state(&database_url, mcps).await;
    let session = s.store.create_session("again", "pat", 600).await.unwrap();
    for mcp in &s.config.mcps {
        connect(&s, "again", &mcp.id).await;
    }
    let first = hold(&s, "again", "mcp-0").await;
    let fails = hold(&s, "again", "mcp-1").await;
    let router = super::routes().with_state(s.clone());
    let mut stream = follow(&router, &session, "")
        .await
        .into_body()
        .into_data_stream();
    next(&mut stream).await.expect("the page");
    fails.send(Verified::Unknown).unwrap();
    let sent = next(&mut stream).await.expect("the failure");
    assert!(sent.contains("Configured"), "{sent}");

    let again = hold(&s, "again", "mcp-1").await;
    connect(&s, "again", "mcp-0").await;
    let anew = hold(&s, "again", "mcp-0").await;
    first.send(Verified::Yes).unwrap();
    let sent = next(&mut stream).await.expect("the page, whole");
    assert!(sent.contains("Checking…"), "{sent}");
    again.send(Verified::Yes).unwrap();
    let sent = next(&mut stream).await.expect("what came of it");
    assert!(
        sent.contains("badge-mcp-1") && sent.contains("Connected"),
        "{sent}"
    );
    drop(anew);
}

/// What was asked for with a session is not sent once that has ended.
#[tokio::test]
async fn a_page_whose_session_has_ended_is_sent_no_answer() {
    let Some(database_url) = database() else {
        return;
    };
    let s = state(&database_url, registry(1, &silent().await)).await;
    connect(&s, "leaves", "mcp-0").await;
    let session = s.store.create_session("leaves", "pat", 600).await.unwrap();
    let held = hold(&s, "leaves", "mcp-0").await;
    let router = super::routes().with_state(s.clone());
    let mut stream = follow(&router, &session, "")
        .await
        .into_body()
        .into_data_stream();
    next(&mut stream).await.expect("the page");
    s.store.delete_session(&session).await.unwrap();
    held.send(Verified::Yes).unwrap();
    let rest = stream.map(|sent| String::from_utf8(sent.unwrap().to_vec()).unwrap());
    let rest = tokio::time::timeout(WAIT, rest.collect::<String>()).await;
    let rest = rest.expect("the stream ends");
    assert!(!rest.contains("Connected"), "{rest}");
}

/// Saving leads to the page, where what was saved is a question of its own. Its
/// form is the one it was, and one that askamastar sends: that keeps what is
/// being typed in it in another window, and empties it in this one.
#[tokio::test]
async fn what_is_saved_is_asked_about_anew() {
    let Some(database_url) = database() else {
        return;
    };
    let s = state(&database_url, registry(1, &backend("home").await)).await;
    connect(&s, "saves", "mcp-0").await;
    let session = s.store.create_session("saves", "pat", 600).await.unwrap();
    let router = super::routes().with_state(s.clone());
    let act = async |address: &str, body: &str| {
        let request = signed_in("POST", address, &session, true, Some(body.into()));
        send(&router, request, WAIT).await.1
    };
    let form = |page: &str| {
        let at = page.find(r#"id="credentials-mcp-0"#).expect("the form");
        page[at..].split('>').next().unwrap().to_string()
    };
    let before = form(&page(&router, &session).await);

    let refused = act("/dashboard/mcp-0/credentials", "username=&password=").await;
    assert!(refused.contains("Username cannot be empty"), "{refused}");
    let saved = act(
        "/dashboard/mcp-0/credentials",
        "username=sam&password=hunter2",
    )
    .await;
    assert!(
        saved.contains("to /dashboard") && saved.contains("Saved"),
        "{saved}"
    );
    assert!(!saved.contains("hunter2"), "{saved}");
    let after = page(&router, &session).await;
    assert_eq!(form(&after), before);
    assert!(before.contains("document.body.send"), "{before}");
    assert!(
        after.contains("Checking…") && !after.contains("hunter2"),
        "{after}"
    );

    let gone = act("/dashboard/mcp-0/disconnect", "").await;
    assert!(
        gone.contains("to /dashboard") && gone.contains("Disconnected"),
        "{gone}"
    );
    assert!(page(&router, &session).await.contains("Not configured"));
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
    let s = state(&database_url, registry(6, &silent().await)).await;
    let session = s.store.create_session("costs", "pat", 600).await.unwrap();
    let router = super::routes().with_state(s.clone());
    let (mut pages, mut answers) = (Vec::new(), Vec::new());
    let (mut page_size, mut answer_size) = (0, 0);
    for _ in 0..TIMES {
        for mcp in &s.config.mcps {
            connect(&s, "costs", &mcp.id).await;
        }
        let held = hold(&s, "costs", "mcp-3").await;
        let began = Instant::now();
        page_size = page(&router, &session).await.len();
        pages.push(began.elapsed());
        let mut stream = follow(&router, &session, "")
            .await
            .into_body()
            .into_data_stream();
        next(&mut stream).await.expect("the page");
        let began = Instant::now();
        held.send(Verified::Yes).unwrap();
        answer_size = next(&mut stream).await.expect("the badge").len();
        answers.push(began.elapsed());
    }
    println!("the page: {page_size} B in {:?}", median(pages));
    println!("an answer: {answer_size} B in {:?}", median(answers));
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
        .update_credentials(sub, mcp, Saving::Credentials, |_| {
            Ok::<_, ()>(CredentialSet::from(values))
        })
        .await;
    stored.unwrap().unwrap();
}
