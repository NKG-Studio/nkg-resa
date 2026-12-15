fn main() {
    println!("cargo:rerun-if-changed=ui/resa.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("ui/resa.ico")
            .set("ProductName", "NKG Resa")
            .set("FileDescription", "NKG Resa")
            .compile()
            .expect("无法嵌入 Resa 图标");
    }
}
