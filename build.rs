fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set("ProductName", "FarDock")
            .set("FileDescription", "FarDock")
            .set("OriginalFilename", "fardock.exe");
        let icon = "assets/fardock.ico";
        println!("cargo:rerun-if-changed={icon}");
        if std::path::Path::new(icon).is_file() {
            resource.set_icon(icon);
        }
        resource.compile()?;
    }
    Ok(())
}
