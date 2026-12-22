//! The page in front of the dashboard, `/`: what the gateway is, and the way
//! in. Someone already signed in goes straight to the dashboard.

use askamastar::{Address as _, Page, get, view};
use koan_kit_web as kit;

use super::dashboard::Dashboard;
use crate::auth::extract::MaybeSession;
use crate::web::assets;

#[get("/")]
pub(in crate::web) struct SignIn {}

#[view("sign_in/page.html")]
pub(in crate::web) struct SignInView {}

impl Page for SignIn {
    type Cx = MaybeSession;
    type View = SignInView;

    async fn load(
        &self,
        MaybeSession(session): &MaybeSession,
    ) -> axum::response::Result<SignInView> {
        match session {
            Some(_) => Err(Dashboard::at().redirect().into()),
            None => Ok(SignInView {}),
        }
    }
}
