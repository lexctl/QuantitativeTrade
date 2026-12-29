//! The admin window of the QuantitativeTrade server: start, stop and configure
//! `hc-server`.

pub mod api;
pub mod config;
pub mod system;
mod ui;

pub use ui::App;

use nsh_core::prelude::*;

#[native_module("hcapp/admin")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}
