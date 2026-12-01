//! Windows: embed the app icon (resource id 1, which main.rs hands to Rune for the windows'
//! title bar, taskbar and Alt+Tab icon) and version info shown in Explorer's Properties.
//! Cross-compiling from Linux uses mingw-w64's windres.

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/choral-chambers.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon_with_id("../../packaging/choral-chambers.ico", "1")
        .set("ProductName", "Choral Chambers")
        .set("FileDescription", "Choral Chambers")
        .set("LegalCopyright", "© 2026 SamHavocH, MIT License");
    if let Err(e) = res.compile() {
        panic!("embedding the Windows icon resource: {e}");
    }
}
