//! Gives the Windows exe its icon and version details. GPUI adds the manifest.
//! Lets the Mac app start on versions of macOS without all of Core Audio.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=icons/roomferry.ico");
    // The functions for process taps came with macOS 14.2; the app checks before it calls them.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg-bins=-Wl,-weak_framework,CoreAudio");
    }
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("icons/roomferry.ico")
            .set("ProductName", "RoomFerry")
            // Windows shows this as the app's name, in Task Manager for one.
            .set("FileDescription", "RoomFerry")
            .set("CompanyName", "RoomFerry")
            .set("OriginalFilename", "roomferry.exe")
            .set("LegalCopyright", "MIT License")
            .compile()
            .expect("could not compile the Windows resources");
    }
}
