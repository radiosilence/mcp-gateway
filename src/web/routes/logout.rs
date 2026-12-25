//! Signing out, which the dashboard's header posts to.

use askamastar::{Address as _, post};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse as _, Response};

use crate::state::AppState;
use crate::web::routes::index::SignIn;

#[post("/logout")]
pub struct SignOut {}

/// End this gateway's session and go to the sign-in page. The issuer's own
/// session serves other relying parties, so it stays.
/// Its answer clears the cookie, so the browser loads the next page whole and
/// nothing typed on this one is left.
pub async fn sign_out(
    State(s): State<AppState>,
    headers: HeaderMap,
    SignOut {}: SignOut,
) -> Response {
    let cookies = crate::auth::routes::end_session(&s, &headers).await;
    let mut response = SignIn::at().redirect().into_response();
    for cookie in cookies {
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    response
}
