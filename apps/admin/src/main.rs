//! Runs the admin app in a Windows window.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
fn main() -> impl std::process::Termination {
    use nsh_platform_windows as platform;

    env_logger::init();
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<hc_admin::App>()),
        platform::AppOptions {
            title: "QuantitativeTrade 管理".to_owned(),
            app_id: "com.hcapp.admin".to_owned(),
            size: (1060, 780),
            appearance: platform::Appearance::Dark,
            ..Default::default()
        },
    )
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("Run this app on Windows; build the iPhone app with nsh package.");
}
