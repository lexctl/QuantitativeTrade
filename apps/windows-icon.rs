fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=app.ico");
        winresource::WindowsResource::new()
            .set("ProductName", "QuantitativeTrade")
            .set(
                "FileDescription",
                if std::env::var("CARGO_PKG_NAME").as_deref() == Ok("hc-admin") {
                    "QuantitativeTrade 管理"
                } else {
                    "QuantitativeTrade"
                },
            )
            .set_icon("app.ico")
            .compile()
            .expect("embed QuantitativeTrade window icon");
    }
}
