#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod artwork;
mod backup;
mod cli;
mod connections;
mod conversation;
mod dock;
mod editor;
mod files;
mod find;
mod git;
mod input;
mod keys;
mod layout;
mod legacy_import;
mod local_fs;
mod marketplace;
mod model;
mod online;
mod platform;
mod plugins;
mod pricing;
mod projects;
mod provider;
mod providers;
mod quota;
mod remote;
mod session_history;
mod settings;
mod sqlite;
mod style;
mod subagents;
mod surface;
mod templates;
mod terminal;
mod terminal_tabs;
mod terminal_view;
mod titlebar;
mod tree;
mod ui;
mod workspace;
mod wsl;

use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use workspace::{Open, Workspace};

fn main() {
    let initial = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    #[cfg(target_os = "macos")]
    if initial.as_deref() == Some(std::path::Path::new("--check-text-rendering")) {
        // MacPlatform must be created on the main thread. No window or workspace is opened.
        let platform = gpui_platform::current_platform(false);
        if let Err(error) = platform::text_check::verify(platform.text_system().as_ref()) {
            eprintln!("GPUI text check failed: {error:#}");
            std::process::exit(1);
        }
        return;
    }
    if initial.as_deref() == Some(std::path::Path::new("--claude-statusline")) {
        settings::statusline::handle();
        return;
    }
    if initial.as_deref() == Some(std::path::Path::new("--agy-statusline")) {
        settings::statusline::agy::handle();
        return;
    }
    // Both protocols are headless, even for malformed or unsupported callbacks.
    if let Some(mode @ ("--subagent-hook" | "__hook")) =
        initial.as_deref().and_then(|arg| arg.to_str())
    {
        subagents::bridge::handle(mode == "__hook");
        return;
    }
    #[cfg(windows)]
    let initial = if initial.as_deref() == Some(std::path::Path::new("--open-terminal")) {
        let Some(request) = workspace::explorer::request(std::env::args_os().skip(2)) else {
            return;
        };
        request
    } else {
        Open::Normal(initial)
    };
    #[cfg(not(windows))]
    let initial = Open::Normal(initial);
    let application = gpui_platform::application().with_assets(artwork::Artwork);
    application.run(move |cx: &mut App| {
        let minimum = size(px(820.), px(540.));
        let mut initial_size = size(px(1180.), px(760.));
        if let Some(display) = cx.primary_display() {
            let usable = display.visible_bounds().size;
            initial_size.width = (usable.width - px(32.)).clamp(minimum.width, initial_size.width);
            initial_size.height =
                (usable.height - px(76.)).clamp(minimum.height, initial_size.height);
        }
        let bounds = Bounds::centered(None, initial_size, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(minimum),
            app_owns_titlebar_drag: cfg!(target_os = "macos"),
            titlebar: Some(TitlebarOptions {
                title: Some("CLI-Manager".into()),
                appears_transparent: cfg!(any(windows, target_os = "macos")),
                ..Default::default()
            }),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            // 统计长图会短暂打开另一个窗口，只有主窗口关闭才退出。
            let main = window.window_handle().window_id();
            cx.on_window_closed(move |cx, closed| {
                if closed == main {
                    cx.quit();
                }
            })
            .detach();
            cx.new(|cx| Workspace::new(initial, window, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("CLI-Manager: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}
