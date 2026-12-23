//! Who is signed in: for an action as an extractor, so a handler cannot be
//! written without it, and for a page as it is loaded.

use axum::extract::FromRequestParts;
use axum::http::HeaderMap;
use axum::http::request::Parts;
use axum::response::{Redirect, Result as Answer};

use crate::auth::routes::current_session;
use crate::error::AppError;
use crate::state::AppState;
use crate::store::Session;

/// For pages a browser navigates to: not signed in redirects to the front page,
/// and not to the login. The issuer remembers who signed in there and answers
/// without asking, so going back to a page after signing out would sign the
/// person in again.
///
/// The page followed in place answers 401 instead, since the fetch would follow
/// the redirect. The browser then loads the address itself, and is redirected.
///
/// A page and its parts ask each time they are loaded: one may be open when its
/// session ends.
pub async fn page_session(state: &AppState, headers: &HeaderMap) -> Answer<Session> {
    match current_session(state, headers).await? {
        Some(session) => Ok(session),
        None if askama_datastar::is_datastar(headers) => Err(AppError::Unauthorized.into()),
        None => Err(Redirect::to("/").into()),
    }
}

/// The session when there is one, for a page anyone may see.
pub struct MaybeSession(pub Option<Session>);

impl FromRequestParts<AppState> for MaybeSession {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        current_session(state, &parts.headers).await.map(Self)
    }
}

/// For the endpoints Datastar fetches. A redirect would be followed by the
/// fetch, so an expired session answers 401 instead.
///
/// Requests must carry `Datastar-Request`. A cross-site form cannot set a
/// custom header, and SameSite=Lax alone lets sibling subdomains post with the
/// session cookie.
pub struct FragmentSession(pub Session);

impl FromRequestParts<AppState> for FragmentSession {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        if !askama_datastar::is_datastar(&parts.headers) {
            return Err(AppError::Forbidden);
        }
        current_session(state, &parts.headers)
            .await?
            .map(Self)
            .ok_or(AppError::Unauthorized)
    }
}
