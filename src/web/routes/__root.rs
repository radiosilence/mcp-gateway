//! What is around every route: the state that they read, and that none of what
//! they answer is stored.

use axum::Router;
use axum::http::{HeaderValue, header};
use axum::middleware::map_response;
use axum::response::Response;

/// What a page is loaded from.
pub type Context = crate::state::AppState;

pub fn layer(router: Router<Context>) -> Router<Context> {
    router.layer(map_response(unstored))
}

/// Who is signed in, and what they have stored, is not for whoever goes back to
/// the page after they have signed out.
async fn unstored(mut page: Response) -> Response {
    page.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    page
}
