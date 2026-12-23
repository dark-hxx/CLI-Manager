fn main() -> std::io::Result<()> {
    clim_plugin_sdk::serve(
        "demo.hello",
        env!("CARGO_PKG_VERSION"),
        |command, settings| match command {
            "greet" if settings.get("compact") == Some(&true) => "Hi!".into(),
            "greet" => "Hello from your plugin!".into(),
            _ => "Unknown command".into(),
        },
    )
}
