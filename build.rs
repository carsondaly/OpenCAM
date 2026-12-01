fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/opencam.ico");
        winresource::WindowsResource::new()
            .set("ProductName", "OpenCAM")
            .set("FileDescription", "OpenCAM")
            .set_icon("assets/opencam.ico")
            .compile()
            .expect("Could not embed the OpenCAM Windows icon");
    }
}
