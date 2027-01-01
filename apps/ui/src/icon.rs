//! The prototype's line icons, on a 24 by 24 grid.

use nsh_core::{
    element::{AdaptiveColor, ImageSrc, svg},
    prelude::*,
};

pub const MARKET: &str = "M6 3v4m0 10v4M3 7h6v10H3z M17 3v2m0 8v8M14 5h6v8h-6z";
/// A funnel: screening the market down to what matches.
pub const SCREEN: &str = "M4 5h16l-6 7v6l-4 2v-8z";
pub const STRATEGY: &str = "M12 3l10 5-10 5L2 8z M2 12l10 5 10-5M2 16l10 5 10-5";
pub const REVIEW: &str = "M5 3h14v18H5z M8 8h8 M8 12h5 M8 16l2 2 5-5";
pub const PROFILE: &str = "M16 7a4 4 0 1 1-8 0 4 4 0 1 1 8 0M4 21v-2a8 6 0 0 1 16 0v2";
pub const DATA: &str = "M4 6c0-5 16-5 16 0s-16 5-16 0v12c0 5 16 5 16 0V6M4 12c0 5 16 5 16 0";
pub const FORWARD: &str = "M9 5l7 7-7 7";
pub const BACK: &str = "M15 5l-7 7 7 7";
pub const SEARCH: &str = "M18 11a7 7 0 1 1-14 0 7 7 0 1 1 14 0M16 16l5 5";
pub const RADAR: &str = "M21 12a9 9 0 1 1-9-9M17 12a5 5 0 1 1-5-5M12 12l8-8M13 12a1 1 0 1 1-2 0 1 1 0 1 1 2 0";
pub const STAR: &str = "M12 3l2.8 5.8 6.2.9-4.5 4.4 1.1 6.3-5.6-3-5.6 3 1.1-6.3L3 9.7l6.2-.9z";
pub const CLOSE: &str = "M6 6l12 12M18 6L6 18";

/// `path` in `color`, which may follow a signal.
pub fn icon(path: &str, size: f32, color: impl IntoReactive<AdaptiveColor>) -> impl IntoElement {
    let markup = format!(
        r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"#
    );
    svg(ImageSrc::svg_markup(&markup))
        .w(px(size))
        .h(px(size))
        .text_color(color)
}
