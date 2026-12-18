fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/Dopamine.ico");
        println!("cargo:rerun-if-changed=Cargo.toml");
        let author = env!("CARGO_PKG_AUTHORS");
        winresource::WindowsResource::new()
            .set_icon("assets/Dopamine.ico")
            .set("ProductName", "Dopamine")
            .set("FileDescription", "Dopamine")
            .set("OriginalFilename", "Dopamine.exe")
            .set("CompanyName", author)
            .set("LegalCopyright", &format!("© 2026 {author}"))
            .compile()
            .expect("Could not embed Windows icon and version information");
    }
}
