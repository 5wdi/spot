// Gives spot.exe its icon and full version details (publisher, version,
// copyright) so Windows and antivirus tools see a normal, identifiable program.
fn main() {
    println!("cargo:rerun-if-changed=assets/spot.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let version = env!("CARGO_PKG_VERSION");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/spot.ico");
        res.set("FileDescription", "spot music player");
        res.set("ProductName", "spot");
        res.set("CompanyName", "5wdi");
        res.set("LegalCopyright", "Copyright (c) 2026 5wdi");
        res.set("OriginalFilename", "spot.exe");
        res.set("InternalName", "spot");
        res.set("FileVersion", version);
        res.set("ProductVersion", version);
        res.set("Comments", "Free music player for Windows. Source: https://github.com/5wdi/spot");
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't add the exe icon: {}", e);
        }
    }
}
