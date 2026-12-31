//! Gives the Windows exe its icon and version details. GPUI adds the manifest.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=icons/roomcast.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("icons/roomcast.ico")
            .set("ProductName", "Roomcast")
            // Windows shows this as the app's name, in Task Manager for one.
            .set("FileDescription", "Roomcast")
            .set("CompanyName", "Roomcast")
            .set("OriginalFilename", "roomcast.exe")
            .set("LegalCopyright", "MIT License")
            .compile()
            .expect("could not compile the Windows resources");
    }
}
