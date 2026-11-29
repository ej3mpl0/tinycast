fn main() {
    println!("cargo:rerun-if-changed=assets/tinycast.ico");
    println!("cargo:rerun-if-changed=assets/tinycast.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/tinycast.ico")
            .set("ProductName", "Tinycast")
            .set("FileDescription", "Tinycast launcher")
            .set("LegalCopyright", "AGPL-3.0")
            .set_manifest_file("assets/tinycast.manifest");
        if let Err(err) = res.compile() {
            println!("cargo:warning=could not embed Windows resources: {err}");
        }
    }
}
