//! Runs the app in a Windows window; the iPhone app is built by `nsh package`.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
fn main() -> impl std::process::Termination {
    use nsh_platform_windows as platform;

    env_logger::init();
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<hc_mobile::App>()),
        platform::AppOptions {
            title: "QuantitativeTrade".to_owned(),
            app_id: "com.hcapp.mobile".to_owned(),
            size: (1200, 760),
            appearance: platform::Appearance::Dark,
            ..Default::default()
        },
    )
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("Run this binary on Windows; build the iPhone app with nsh package.");
}
