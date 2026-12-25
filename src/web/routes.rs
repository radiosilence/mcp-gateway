//! Written by `sdo` from the files in `routes/`. What is changed here is lost.

use ::askamastar::RouterExt as _;

#[path = "routes"]
pub mod __root {
    #[path = "__root.rs"]
    mod __file;
    pub use __file::*;
}

#[path = "routes"]
pub mod dashboard {
    #[path = "dashboard.rs"]
    mod __file;
    pub use __file::*;

    #[path = "dashboard/-badge.rs"]
    pub mod _badge;

    #[path = "dashboard/-panel.rs"]
    pub mod _panel;

    #[path = "dashboard/-setting.rs"]
    pub mod _setting;
}

#[path = "routes"]
pub mod index {
    #[path = "index.rs"]
    mod __file;
    pub use __file::*;
}

#[path = "routes"]
pub mod logout {
    #[path = "logout.rs"]
    mod __file;
    pub use __file::*;
}

#[rustfmt::skip]
pub fn router() -> ::axum::Router<__root::Context> {
    __root::layer(::axum::Router::new()
        .page::<index::SignIn>()                // GET  /
        .page::<dashboard::Dashboard>()         // GET  /dashboard
        .handle(dashboard::_panel::save)        // POST /dashboard/{mcp}/credentials
        .handle(dashboard::_panel::disconnect)  // POST /dashboard/{mcp}/disconnect
        .handle(dashboard::_setting::save)      // POST /dashboard/{mcp}/settings/{field}
        .handle(logout::sign_out)               // POST /logout
    )
}
