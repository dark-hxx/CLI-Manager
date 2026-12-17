fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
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
