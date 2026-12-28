fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=app.ico");
        winresource::WindowsResource::new()
            .set_icon("app.ico")
            .compile()
            .expect("embed HcApp window icon");
    }
}
