use clim_plugin_sdk::{Activity, HostContext};
use std::cell::{Cell, RefCell};

fn main() -> std::io::Result<()> {
    let host = RefCell::new(None::<HostContext>);
    let activity = Cell::new(Activity::Idle);
    clim_plugin_sdk::serve_with_host(
        "demo.hello",
        env!("CARGO_PKG_VERSION"),
        |_, settings| {
            let snapshot = host.borrow();
            let Some(ctx) = snapshot.as_ref() else {
                return "No host context".into();
            };
            let Some(ui) = &ctx.presentation else {
                return "No presentation".into();
            };
            let zh = ui.locale == "zh-CN";
            let t = |cn, en| if zh { cn } else { en };
            let state = if !ctx.supports("agent.activity.v1") {
                t("不可用", "unavailable")
            } else if !ctx.granted("agent.activity") {
                t("未共享", "not shared")
            } else {
                match activity.get() {
                    Activity::Idle => t("空闲", "Idle"),
                    Activity::Working => t("运行中", "Working"),
                    Activity::Waiting => t("等待中", "Waiting"),
                    Activity::Success => t("已完成", "Success"),
                    Activity::Error => t("出错", "Error"),
                }
            };
            let mode = if ui.light {
                t("浅色", "Light")
            } else {
                t("深色", "Dark")
            };
            if settings.get("compact") == Some(&true) {
                return format!("{mode} · {state}");
            }
            let accent = ui.colors.get("accent").map_or("-", String::as_str);
            format!(
                "{} · {} · {mode} · {accent} · {state}",
                ctx.host_version, ctx.platform
            )
        },
        |ctx| *host.borrow_mut() = Some(ctx),
        |state| activity.set(state),
    )
}
