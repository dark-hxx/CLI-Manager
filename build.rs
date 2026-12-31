fn main() -> std::io::Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};
    println!("cargo:rerun-if-changed=build.rs");
    // The release source is chosen by the distributor, never by a workspace or a response.
    for (name, default) in [
        ("CLI_MANAGER_REPOSITORY", "dark-hxx/CLI-Manager"),
        ("CLI_MANAGER_BRANCH", "clim-gpui"),
        ("CLI_MANAGER_CHANNEL", "gpui"),
        ("CLI_MANAGER_AUTHOR", "dark-hxx"),
    ] {
        println!("cargo:rerun-if-env-changed={name}");
        let value = std::env::var(name).unwrap_or_else(|_| default.to_owned());
        let segment = |s: &str| {
            !s.is_empty()
                && s.len() <= 100
                && !s.contains("..")
                && s != "."
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c))
        };
        let valid = match name {
            "CLI_MANAGER_REPOSITORY" => value
                .split_once('/')
                .is_some_and(|(a, b)| segment(a) && segment(b)),
            "CLI_MANAGER_BRANCH" => value.len() <= 200 && value.split('/').all(segment),
            "CLI_MANAGER_CHANNEL" => matches!(value.as_str(), "gpui" | "gpui-preview"),
            _ => segment(&value),
        };
        assert!(valid, "Invalid {name}");
        println!("cargo:rustc-env={name}={value}");
    }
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
