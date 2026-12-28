pub mod ai;
pub mod api;
pub mod auth;
pub mod config;
pub mod logfile;
pub mod market;
pub mod store;
pub mod sync;

use std::sync::Arc;

use axum::{Router, middleware};

use crate::{api::Services, auth::Auth};

pub fn app(token: &str, services: Services) -> Result<Router, String> {
    let auth = Arc::new(Auth::new(token)?);
    Ok(api::routes(Arc::new(services))
        .layer(middleware::from_fn_with_state(auth, auth::require_token)))
}
