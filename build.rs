fn main() -> std::io::Result<()> {
    use sha2::{Digest, Sha256};
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/marketplace.json");
    let bytes = std::fs::read("packaging/marketplace.json")?;
    println!(
        "cargo:rustc-env=MARKET_DEFAULT_SHA256={:x}",
        Sha256::digest(bytes)
    );
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set("ProductName", "CLI-Manager")
            .set("FileDescription", "CLI-Manager")
            .set("InternalName", env!("CARGO_PKG_NAME"))
            .set("OriginalFilename", concat!(env!("CARGO_PKG_NAME"), ".exe"));
        let icon = "assets/app.ico";
        println!("cargo:rerun-if-changed={icon}");
        resource.set_icon(icon);
        resource.compile()?;
    }
    Ok(())
}
