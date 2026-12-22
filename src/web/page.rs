//! The pages, one module each, named as the UI names them. Each is an askamastar
//! `Page`: its address, what it reads from the request, and the view it draws,
//! whose template extends `templates/layout.html`.

pub(super) mod dashboard;
pub(super) mod sign_in;
