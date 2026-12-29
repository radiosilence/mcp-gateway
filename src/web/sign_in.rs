//! Signing in, as a browser does it and with somebody reading or writing the
//! database meanwhile. The issuer is a fake that holds a code to its PKCE
//! challenge, as Hydra does.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Form, State};
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use axum::routing::post;
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use tower::ServiceExt as _;

use super::fixture::{database, serve, state};
use crate::auth::cookie::{OAUTH_COOKIE, SESSION_COOKIE};

fn sha256(text: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(text))
}

/// Codes not redeemed yet, each with who signed in for it and its challenge.
#[derive(Clone, Default)]
struct Issuer(Arc<Mutex<HashMap<String, (String, String)>>>);

impl Issuer {
    /// The code `who` comes back with, having signed in for `challenge`.
    fn code(&self, who: &str, challenge: &str) -> String {
        let code = format!("code-of-{who}");
        let signed_in = (who.to_string(), challenge.to_string());
        self.0.lock().unwrap().insert(code.clone(), signed_in);
        code
    }

    fn unused(&self, code: &str) -> bool {
        self.0.lock().unwrap().contains_key(code)
    }
}

async fn token(
    State(issuer): State<Issuer>,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Json<Value>, StatusCode> {
    let signed_in = issuer.0.lock().unwrap().remove(&form["code"]);
    let (who, challenge) = signed_in.ok_or(StatusCode::BAD_REQUEST)?;
    if sha256(&form["code_verifier"]) != challenge {
        return Err(StatusCode::BAD_REQUEST);
    }
    let claims = json!({"sub": who, "preferred_username": who}).to_string();
    let id_token = format!("e30.{}.", URL_SAFE_NO_PAD.encode(claims));
    Ok(Json(json!({"id_token": id_token})))
}

/// What the database holds about a login, in the order of its columns.
type Row = (String, String, String, OffsetDateTime);

/// A login at the issuer, as the browser that began it knows it.
struct Login {
    cookie: String,
    state: String,
    challenge: String,
}

struct Gateway {
    router: Router,
    issuer: Issuer,
    database: PgPool,
}

impl Gateway {
    /// `None`, to skip, locally without a Postgres.
    async fn new() -> Option<Self> {
        let database_url = database()?;
        let issuer = Issuer::default();
        let tokens = Router::new().route("/oauth2/token", post(token));
        let address = serve(tokens.with_state(issuer.clone())).await;
        let mut s = state(&database_url, Vec::new()).await;
        Arc::get_mut(&mut s.config).unwrap().hydra_issuer =
            address.trim_end_matches("/graphql").into();
        Some(Self {
            router: super::routes().with_state(s),
            issuer,
            database: PgPool::connect(&database_url).await.unwrap(),
        })
    }

    async fn ask(&self, address: &str, cookie: &str) -> Response {
        let request = Request::builder()
            .uri(address)
            // What the rate limit counts by.
            .header("x-forwarded-for", "203.0.113.1")
            .header(header::COOKIE, cookie);
        let request = request.body(Body::empty()).unwrap();
        self.router.clone().oneshot(request).await.unwrap()
    }

    async fn log_in(&self) -> Login {
        let answer = self.ask("/login", "").await;
        assert_eq!(answer.status(), StatusCode::FOUND);
        let issuer = answer.headers()[header::LOCATION].to_str().unwrap();
        let issuer = url::Url::parse(issuer).unwrap();
        let query: HashMap<_, _> = issuer.query_pairs().into_owned().collect();
        Login {
            cookie: set(&answer, OAUTH_COOKIE).expect("no cookie for the login"),
            state: query["state"].clone(),
            challenge: query["code_challenge"].clone(),
        }
    }

    async fn come_back(&self, code: &str, state: &str, cookie: &str) -> Response {
        let address = format!("/auth/callback?code={code}&state={state}");
        self.ask(&address, &format!("{OAUTH_COOKIE}={cookie}"))
            .await
    }

    /// The row of `login`, whether it is found by the cookie's id or its hash.
    async fn row(&self, login: &Login) -> Row {
        sqlx::query_as("SELECT id, csrf, verifier, expires_at FROM oauth_flows WHERE id = ANY($1)")
            .bind([login.cookie.clone(), sha256(&login.cookie)])
            .fetch_one(&self.database)
            .await
            .unwrap()
    }
}

/// What `answer` sets the cookie `name` to, if it sets it.
fn set(answer: &Response, name: &str) -> Option<String> {
    let cookies = answer.headers().get_all(header::SET_COOKIE).iter();
    let mut cookies = cookies.filter_map(|c| c.to_str().unwrap().split_once('='));
    let (_, value) = cookies.find(|(set, _)| *set == name)?;
    Some(value.split(';').next().unwrap().to_string())
}

#[tokio::test]
async fn signing_in_leads_to_the_dashboard() {
    let Some(gateway) = Gateway::new().await else {
        return;
    };
    let login = gateway.log_in().await;
    let code = gateway.issuer.code("pat", &login.challenge);
    let back = gateway.come_back(&code, &login.state, &login.cookie).await;
    assert_eq!(back.status(), StatusCode::FOUND);
    assert_eq!(back.headers()[header::LOCATION], "/dashboard");
    assert_eq!(set(&back, OAUTH_COOKIE).as_deref(), Some(""));

    let session = set(&back, SESSION_COOKIE).unwrap();
    let cookie = format!("{SESSION_COOKIE}={session}");
    let page = gateway.ask("/dashboard", &cookie).await;
    assert_eq!(page.status(), StatusCode::OK);
    let page = axum::body::to_bytes(page.into_body(), usize::MAX).await;
    assert!(String::from_utf8_lossy(&page.unwrap()).contains(">pat</span>"));
}

/// The row is taken away so that the person's own callback is refused and leaves
/// their code unused, then put back for somebody who has read the code from the
/// issuer's database.
#[tokio::test]
async fn a_login_is_not_taken_over_by_removing_its_row_and_putting_it_back() {
    let Some(gateway) = Gateway::new().await else {
        return;
    };
    let login = gateway.log_in().await;
    let row = gateway.row(&login).await;
    let (id, csrf, verifier, expires_at) = &row;
    sqlx::query("DELETE FROM oauth_flows WHERE id = $1")
        .bind(id)
        .execute(&gateway.database)
        .await
        .unwrap();
    let code = gateway.issuer.code("victim", &login.challenge);
    let refused = gateway.come_back(&code, &login.state, &login.cookie).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert!(gateway.issuer.unused(&code));

    sqlx::query("INSERT INTO oauth_flows (id, csrf, verifier, expires_at) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(csrf)
        .bind(verifier)
        .bind(expires_at)
        .execute(&gateway.database)
        .await
        .unwrap();
    // The issuer's database has the state as well.
    for state in [csrf, &login.state] {
        let theirs = gateway.come_back(&code, state, id).await;
        assert_eq!(set(&theirs, SESSION_COOKIE), None, "took over the login");
    }

    // Nor does the browser still hold the login, for a code it might be sent.
    assert_eq!(set(&refused, OAUTH_COOKIE).as_deref(), Some(""));
}

/// Somebody signs in at the issuer as themselves, for the challenge that the row
/// gives away, and sends the browser back with their code.
#[tokio::test]
async fn a_browser_is_not_signed_in_as_somebody_who_read_the_row_of_its_login() {
    let Some(gateway) = Gateway::new().await else {
        return;
    };
    let login = gateway.log_in().await;
    let (_, csrf, verifier, _) = gateway.row(&login).await;
    let code = gateway.issuer.code("attacker", &sha256(&verifier));
    let sent = gateway.come_back(&code, &csrf, &login.cookie).await;
    assert_eq!(
        set(&sent, SESSION_COOKIE),
        None,
        "signed in as the attacker"
    );

    // Being sent there does not end the person's own login.
    let code = gateway.issuer.code("pat", &login.challenge);
    let back = gateway.come_back(&code, &login.state, &login.cookie).await;
    assert_eq!(back.status(), StatusCode::FOUND);
    assert!(set(&back, SESSION_COOKIE).is_some());
}
