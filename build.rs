fn main() -> std::io::Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/market.pub");
    let public = include_str!("packaging/market.pub").trim();
    let key = STANDARD
        .decode(public)
        .ok()
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .and_then(|bytes| ed25519_dalek::VerifyingKey::from_bytes(&bytes).ok());
    assert!(
        key.is_some_and(|key| !key.is_weak()),
        "Invalid Ed25519 public key in packaging/market.pub"
    );
    println!("cargo:rustc-env=MARKET_OFFICIAL_KEY={public}");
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
