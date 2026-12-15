// Gives spot.exe its icon in Explorer and the taskbar.
fn main() {
    println!("cargo:rerun-if-changed=assets/spot.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/spot.ico");
        res.set("FileDescription", "spot");
        res.set("ProductName", "spot");
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't add the exe icon: {}", e);
        }
    }
}
