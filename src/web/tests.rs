//! The dashboard as a browser asks for it, against a real Postgres.

use axum::http::{StatusCode, header};
use tower::ServiceExt as _;

use super::fixture::{database, signed_in, state};
use crate::auth::cookie::SESSION_COOKIE;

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
