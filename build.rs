fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico");
        resource.set("ProductName", "Hollerboard");
        resource.set("FileDescription", "Hollerboard");
        resource.set("CompanyName", "Tsprnay");
        resource.set("LegalCopyright", "Copyright 2026 Tsprnay");
        resource.compile().expect("cannot embed the Windows resources");
    }
}
