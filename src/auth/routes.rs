//! Browser-facing auth routes:
//! - `/login`             — the dashboard session (sign-out is the dashboard's)
//! - `/auth/callback`      — the issuer's return leg
//!
//! All session and flow state is server-side; cookies carry only opaque ids.

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use serde::Deserialize;

use super::cookie::{self, OAUTH_COOKIE, SESSION_COOKIE};
use super::oidc;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::store::Session;

const OAUTH_FLOW_TTL: i64 = 600; // 10 min to complete the round-trip
const SESSION_TTL: i64 = 7 * 24 * 3600; // 1 week

fn session_id(headers: &HeaderMap) -> Option<&str> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    cookie::read_cookie(cookies, SESSION_COOKIE)
}

/// The signed-in session, if any. A store that cannot answer is an error, not
/// a signed-out user.
pub async fn current_session(state: &AppState, headers: &HeaderMap) -> AppResult<Option<Session>> {
    match session_id(headers) {
        Some(id) => state
            .store
            .get_session(id)
            .await
            .map_err(AppError::Unavailable),
        None => Ok(None),
    }
}

fn redirect(location: &str, cookies: &[String]) -> Response {
    let mut resp = Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, location)
        .body(Body::empty())
        .expect("valid redirect");
    for c in cookies {
        append_cookie(&mut resp, c);
    }
    resp
}

fn append_cookie(resp: &mut Response, cookie: &str) {
    if let Ok(v) = HeaderValue::from_str(cookie) {
        resp.headers_mut().append(header::SET_COOKIE, v);
    }
}

/// Start a dashboard login: send the browser to the issuer.
pub async fn login(State(state): State<AppState>) -> AppResult<Response> {
    let flow_id = state.store.create_oauth_flow(OAUTH_FLOW_TTL).await?;
    let flow = state.store.oauth_flow(&flow_id);
    Ok(redirect(
        &oidc::authorize_url(&state.config, &flow.csrf, &flow.verifier),
        &[cookie::set_cookie(OAUTH_COOKIE, &flow_id, OAUTH_FLOW_TTL)],
    ))
}

/// End the dashboard session, returning the cookies that clear it. Only this
/// gateway's session: the issuer's serves other relying parties.
pub async fn end_session(state: &AppState, headers: &HeaderMap) -> Vec<String> {
    if let Some(id) = session_id(headers)
        && let Err(e) = state.store.delete_session(id).await
    {
        tracing::warn!(
            error = format!("{e:#}"),
            "deleting a session at sign-out failed"
        );
    }
    vec![cookie::clear_cookie(SESSION_COOKIE)]
}

#[derive(Deserialize)]
pub struct Callback {
    code: String,
    state: String,
}

pub async fn callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<Callback>,
) -> AppResult<Response> {
    let flow_id = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|c| cookie::read_cookie(c, OAUTH_COOKIE))
        .ok_or(AppError::Unauthorized)?;
    // Before the login is touched, so another site's link cannot end it.
    let flow = state.store.oauth_flow(flow_id);
    if flow.csrf != q.state {
        return Err(AppError::BadRequest("state mismatch".into()));
    }

    let mut answer = finish(&state, flow_id, &flow.verifier, &q.code)
        .await
        .into_response();
    // Refused as well as signed in. Whoever can write to the database can have a
    // login refused by taking its row away, and could put the row back to have
    // the browser finish with a code of theirs.
    append_cookie(&mut answer, &cookie::clear_cookie(OAUTH_COOKIE));
    Ok(answer)
}

/// Finish a login with the issuer's `code`, starting the dashboard session.
async fn finish(
    state: &AppState,
    flow_id: &str,
    verifier: &str,
    code: &str,
) -> AppResult<Response> {
    // Taken first, so a replayed callback finds nothing.
    if !state.store.take_oauth_flow(flow_id).await? {
        return Err(AppError::Unauthorized);
    }

    // Who may sign in is the login provider's decision; a valid code is it.
    let identity = oidc::exchange_code(&state.config, &state.http, code, verifier)
        .await
        .map_err(AppError::Upstream)?;

    let session_id = state
        .store
        .create_session(&identity.subject, &identity.login, SESSION_TTL)
        .await?;

    Ok(redirect(
        "/dashboard",
        &[cookie::set_cookie(SESSION_COOKIE, &session_id, SESSION_TTL)],
    ))
}
