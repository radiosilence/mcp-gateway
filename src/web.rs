//! The web UI: the sign-in page and the dashboard, server-rendered and patched
//! by Datastar.
//!
//! What answers at an address is in the file of [`routes`](mod@routes) named for
//! it, and `sdo` writes the router from those files.
//! What of a page can change while it is open is a part of it, which is loaded
//! and sent by itself. Markup comes from templates and the kit's components
//! alone, so every value in it is escaped exactly once, where a template
//! writes it. ARCHITECTURE.md describes the layout.

use askamastar::RouterExt as _;
use axum::Router;
use axum::routing::get;
use tower_governor::GovernorLayer;
use tower_governor::governor::GovernorConfigBuilder;
use tower_governor::key_extractor::SmartIpKeyExtractor;
use tower_http::compression::CompressionLayer;

use crate::state::AppState;

mod asked;
pub mod assets;
#[cfg(test)]
mod escaping;
#[cfg(test)]
mod fixture;
mod routes;
#[cfg(test)]
mod sign_in;
#[cfg(test)]
mod tests;

pub use asked::Questions;

/// Every route the browser uses, in one place: the pages, the actions they
/// post to, the sign-in round trip, and the assets.
/// A page's or an action's path is on its struct, beside its handler, and
/// askamastar refuses a POST that another site's page sent.
pub fn routes() -> Router<AppState> {
    // Only the sign-in round trip is rate limited, keyed on the client IP from
    // the ingress's forwarding headers: `/login` writes a row per request.
    let governor = GovernorConfigBuilder::default()
        .per_second(2)
        .burst_size(10)
        .key_extractor(SmartIpKeyExtractor)
        .finish()
        .expect("valid governor config for the sign-in routes");
    let limiter = governor.limiter().clone();
    tokio::spawn(async move {
        // The keyed limiter keeps an entry per IP until told to drop idle ones.
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            interval.tick().await;
            limiter.retain_recent();
        }
    });
    let sign_in = Router::new()
        .route("/login", get(crate::auth::routes::login))
        .route("/auth/callback", get(crate::auth::routes::callback))
        .layer(GovernorLayer::new(governor));

    // The typeface is already compressed, so it stays outside the layer.
    Router::new()
        .merge(routes::router())
        .merge(assets::routes())
        .datastar()
        .layer(CompressionLayer::new())
        .merge(assets::font())
        .merge(sign_in)
}
