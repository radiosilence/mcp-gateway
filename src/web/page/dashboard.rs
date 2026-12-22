//! The dashboard, `/dashboard`: a panel per registered MCP, where the person
//! enters its credentials and finds how to add it to Claude.
//!
//! The page is drawn from the gateway's own database alone. What only a
//! backend knows (whether the credentials work, a setting's choices) is a
//! region the page loads once it is up, so a slow backend cannot hold the
//! page.

use askama_datastar::Html;
use askamastar::{Address as _, Page, get, post, view};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use koan_kit_web as kit;

use super::sign_in::SignIn;
use crate::auth::extract::PageSession;
use crate::config::Mcp;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::store::TokenMeta;
use crate::web::{Draw, assets};

pub(in crate::web) mod badge;
pub(in crate::web) mod panel;
pub(in crate::web) mod setting;

#[get("/dashboard")]
pub(in crate::web) struct Dashboard {}

#[view("dashboard/page.html")]
pub(in crate::web) struct DashboardView {
    login: String,
    panels: Vec<Html>,
}

impl DashboardView {
    fn version(&self) -> &'static str {
        crate::VERSION
    }
}

impl Page for Dashboard {
    type Cx = (State<AppState>, PageSession);
    type View = DashboardView;

    async fn load(
        &self,
        (State(s), PageSession(session)): &Self::Cx,
    ) -> axum::response::Result<DashboardView> {
        let mut stored = s
            .store
            .credentials_for(&session.sub, &s.config.mcps)
            .await
            .map_err(AppError::from)?;
        let panels = s
            .config
            .mcps
            .iter()
            .map(|m| panel::Panel::of(s, &session.sub, m, stored.remove(&m.id)).draw())
            .collect();
        Ok(DashboardView {
            login: session.login.clone(),
            panels,
        })
    }
}

#[post("/logout")]
pub(in crate::web) struct SignOut {}

/// End this gateway's session and go to the sign-in page. The issuer's own
/// session serves other relying parties, so it stays.
/// Its answer clears the cookie, so the browser loads the next page whole and
/// nothing typed on this one is left.
pub(in crate::web) async fn sign_out(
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

fn mcp<'a>(s: &'a AppState, id: &str) -> AppResult<&'a Mcp> {
    s.config.mcp(id).ok_or(AppError::NotFound)
}

/// What a backend's answer about stored credentials depends on: when they
/// were last saved, or that there are none.
fn stamp(stored: Option<&TokenMeta>) -> i128 {
    stored.map_or(0, |meta| meta.updated_at.unix_timestamp_nanos())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_registry_says_so() {
        let html = DashboardView {
            login: "somebody".into(),
            panels: Vec::new(),
        }
        .to_string();
        assert!(html.contains("No MCPs configured"), "{html}");
    }

    /// MCP ids may hold `-`, so ids that only joined parts with it collided:
    /// `cal`'s badge was the panel of an MCP called `cal-status`.
    #[test]
    fn no_two_regions_share_an_id() {
        let ids = [
            "cal",
            "cal-status",
            "cal-setting",
            "cal-setting-x",
            "x",
            "cal_x",
        ];
        let mut all = std::collections::HashSet::new();
        for mcp in ids {
            assert!(all.insert(panel::Panel::id_of(mcp)));
            assert!(all.insert(badge::Badge::id_of(mcp)));
            for field in ids {
                assert!(
                    all.insert(setting::Setting::id_of(mcp, field)),
                    "{mcp} {field}"
                );
            }
        }
    }
}
