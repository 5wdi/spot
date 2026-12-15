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
        // says spot never asks for admin rights; the other toolchain adds its own
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            res.set_manifest(
                r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
</assembly>"#,
            );
        }
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't add the exe icon: {}", e);
        }
    }
}
