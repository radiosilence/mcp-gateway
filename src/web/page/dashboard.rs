//! The dashboard, `/dashboard`: a panel per registered MCP, where the person
//! enters its credentials and finds how to add it to Claude.
//!
//! The page is drawn from the gateway's own database alone. What only a
//! backend knows (whether the credentials work, a setting's choices) is asked
//! for as the page is loaded, and the panel it is on follows the answer, so a
//! slow backend cannot hold the page. A panel whose answers are here follows
//! nothing, so a page with nothing left to learn has no stream open.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use askamastar::{Address as _, Live, Page, Part as _, get, post, view};
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response, Result};
use koan_kit_web as kit;

use super::sign_in::SignIn;
use crate::auth::extract::page_session;
use crate::config::Mcp;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::store::{CredentialSet, Session, TokenMeta};
use crate::web::asked::Saved;
use crate::web::assets;
use panel::Panel;

pub(in crate::web) mod badge;
pub(in crate::web) mod panel;
pub(in crate::web) mod setting;

#[get("/dashboard")]
pub(in crate::web) struct Dashboard {}

#[view("dashboard/page.html")]
pub(in crate::web) struct DashboardView {
    login: String,
    panels: Vec<Live<Panel>>,
}

impl DashboardView {
    fn version(&self) -> &'static str {
        crate::VERSION
    }
}

impl Page for Dashboard {
    type Cx = Reader;
    type View = DashboardView;

    async fn load(&self, cx: &Reader) -> Result<DashboardView> {
        let session = cx.session().await?;
        let mcps = &cx.state.config.mcps;
        let stored = cx.state.store.credentials_for(&session.sub, mcps).await;
        let mut stored = stored.map_err(AppError::from)?;
        let mut panels = Vec::with_capacity(mcps.len());
        for mcp in mcps {
            let stored = stored.remove(&mcp.id);
            let saved = saved(&session, mcp, stored.as_ref());
            let asking = badge::ask(cx, mcp, &saved, stored.as_ref())
                + setting::ask(cx, mcp, &saved, stored.as_ref());
            cx.read().insert(mcp.id.clone(), stored);
            // `live` follows an answer from before it reads the panel, so one
            // that lands in between is not missed.
            panels.push(Panel::live((saved, asking), cx).await?);
        }
        // A panel that is on the page as it should be has left its own.
        cx.read().clear();
        Ok(DashboardView {
            login: session.login,
            panels,
        })
    }
}

/// What somebody has stored for an MCP.
type Stored = (CredentialSet, TokenMeta);

fn saved(session: &Session, mcp: &Mcp, stored: Option<&Stored>) -> Saved {
    Saved {
        sub: session.sub.clone(),
        mcp: mcp.id.clone(),
        at: stored.map(|(_, meta)| meta.updated_at),
    }
}

/// Who reads the dashboard.
#[derive(Clone)]
pub(in crate::web) struct Reader {
    state: AppState,
    headers: HeaderMap,
    /// What the page has read for its panels in one query, by MCP. Each takes
    /// its own as the page is loaded and reads it by itself from then on, so no
    /// credentials are held for as long as the page is open.
    read: Arc<Mutex<HashMap<String, Option<Stored>>>>,
}

impl Reader {
    async fn session(&self) -> Result<Session> {
        page_session(&self.state, &self.headers).await
    }

    /// Whether the page itself was asked for. One that is open already asks for
    /// its stream alone.
    fn opens(&self) -> bool {
        !self.headers.contains_key("last-event-id")
    }

    fn read(&self) -> MutexGuard<'_, HashMap<String, Option<Stored>>> {
        self.read.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What is stored for `mcp`, `as_saved`. Not found if that has changed: the
    /// page is loaded in the panel's place then, and asks about what there is
    /// now.
    async fn stored(&self, mcp: &Mcp, as_saved: &Saved) -> Result<Option<Stored>> {
        let read = self.read().remove(&mcp.id);
        if let Some(stored) = read {
            return Ok(stored);
        }
        let session = self.session().await?;
        let store = &self.state.store;
        let stored = store.get_credentials_with_meta(&session.sub, &mcp.id).await;
        let stored = stored.map_err(AppError::from)?;
        match saved(&session, mcp, stored.as_ref()) == *as_saved {
            true => Ok(stored),
            false => Err(AppError::NotFound.into()),
        }
    }
}

impl FromRequestParts<AppState> for Reader {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Infallible> {
        Ok(Self {
            state: state.clone(),
            headers: parts.headers.clone(),
            read: Arc::default(),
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
            "code-cal",
            "x",
            "cal_x",
        ];
        let mut all = std::collections::HashSet::new();
        for mcp in ids {
            assert!(all.insert(panel::Panel::id_of(mcp)));
            assert!(all.insert(badge::Badge::id_of(mcp)));
            for client in ["claude", "claude-code"] {
                assert!(all.insert(panel::Connector::folded_id(mcp, client)));
            }
            for field in ids {
                assert!(
                    all.insert(setting::Setting::id_of(mcp, field)),
                    "{mcp} {field}"
                );
            }
        }
    }
}
