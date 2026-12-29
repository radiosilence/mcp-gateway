//! What the tests of the web UI stand on: a real Postgres, a fake backend, and
//! requests as a signed-in page makes them.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Json, Request};
use axum::http::header;
use axum::routing::post;
use serde_json::{Value, json};

use crate::auth::cookie::SESSION_COOKIE;
use crate::auth::hydra::HydraAdmin;
use crate::config::{Config, Mcp};
use crate::crypto::{Cipher, Signer};
use crate::state::AppState;
use crate::store::Store;

/// The longest an answer may take.
pub const WAIT: Duration = Duration::from_secs(5);

/// The Postgres to run against. Without one a test is skipped, except in CI.
pub fn database() -> Option<String> {
    let url = std::env::var("TEST_DATABASE_URL").ok();
    if url.is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI runs the tests of the web UI: set TEST_DATABASE_URL to a Postgres"
        );
        eprintln!("skipped: set TEST_DATABASE_URL to a Postgres to run the tests of the web UI");
    }
    url
}

/// The address of a backend answering the dashboard's questions with `words`
/// wherever it can: in a setting's choices, as a query's error, as a sync's
/// refusal.
pub async fn backend(words: &'static str) -> String {
    let app = Router::new().route(
        "/graphql",
        post(move |Json(body): Json<Value>| async move {
            let query = body["query"].as_str().unwrap_or_default();
            Json(if query.contains("viewer") {
                json!({"data": {"viewer": {"status": "CONNECTED"}}})
            } else if query.contains("broken") {
                json!({"errors": [{"message": words}]})
            } else if query.contains("mutation") {
                json!({"data": {"set": {"success": false, "error": words}}})
            } else {
                json!({"data": {"options": [
                    {"value": words, "label": words, "isDefault": true},
                    {"value": "plain", "label": words},
                ]}})
            })
        }),
    );
    serve(app).await
}

/// The address of `/graphql` on `backend`, which is served from now on.
pub async fn serve(backend: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, backend).await });
    format!("http://{address}/graphql")
}

/// The gateway serving `mcps`, over the database at `database_url`.
pub async fn state(database_url: &str, mcps: Vec<Mcp>) -> AppState {
    let key = [7; 32];
    let (cipher, signer) = (Cipher::new(&key).unwrap(), Signer::new(&key).unwrap());
    let store = Store::connect(database_url, cipher, signer).await.unwrap();
    store.migrate().await.unwrap();
    let http = reqwest::Client::new();
    let config = Config {
        bind_addr: String::new(),
        public_url: "https://gateway.test".into(),
        database_url: database_url.into(),
        token_enc_key: Vec::new(),
        hydra_issuer: "https://issuer.test".into(),
        hydra_admin_url: "http://127.0.0.1:9".into(),
        oidc_client_id: String::new(),
        oidc_client_secret: String::new(),
        mcps,
    };
    AppState {
        hydra: HydraAdmin::new(&config.hydra_admin_url, &config.public_url, http.clone()).unwrap(),
        config: Arc::new(config),
        store,
        proxy_http: http.clone(),
        http,
        questions: Default::default(),
    }
}

/// A request as the signed-in page makes it: a page load, or Datastar's
/// request when `in_place`, a form's fields as the body of a POST.
pub fn signed_in(
    method: &str,
    address: &str,
    session: &str,
    in_place: bool,
    form: Option<String>,
) -> Request {
    let mut request = Request::builder()
        .method(method)
        .uri(address)
        .header(header::COOKIE, format!("{SESSION_COOKIE}={session}"));
    if in_place {
        request = request.header("datastar-request", "true");
    }
    match form {
        Some(form) => request
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form)),
        None => request.body(Body::empty()),
    }
    .unwrap()
}
