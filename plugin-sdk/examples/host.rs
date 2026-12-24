use clim_plugin_sdk::{Activity, Field, Fields, HostContext, Plugin};
use std::io;

#[derive(Default)]
struct Example {
    host: Option<HostContext>,
    activity: Activity,
}

impl Plugin for Example {
    fn context(&mut self, ctx: HostContext) -> io::Result<()> {
        self.host = Some(ctx);
        Ok(())
    }
    fn activity(&mut self, state: Activity) -> io::Result<()> {
        self.activity = state;
        Ok(())
    }
    fn command(&mut self, _: &str, settings: &Fields) -> io::Result<String> {
        let Some(ctx) = self.host.as_ref() else {
            return Ok("No host context".into());
        };
        let Some(ui) = &ctx.presentation else {
            return Ok("No presentation".into());
        };
        let zh = ui.locale == "zh-CN";
        let t = |cn, en| if zh { cn } else { en };
        let state = if !ctx.supports("agent.activity.v1") {
            t("不可用", "unavailable")
        } else if !ctx.granted("agent.activity") {
            t("未共享", "not shared")
        } else {
            match self.activity {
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
        if settings.get("compact") == Some(&Field::Switch(true)) {
            return Ok(format!("{mode} · {state}"));
        }
        let accent = ui.colors.get("accent").map_or("-", String::as_str);
        let scale = match settings.get("scale") {
            Some(Field::Number(n)) => *n,
            _ => 100,
        };
        let show_platform =
            matches!(settings.get("detail"), Some(Field::Choice(key)) if key=="full");
        let platform = if show_platform {
            format!(" · {}", ctx.platform)
        } else {
            String::new()
        };
        Ok(format!(
            "{}{platform} · {mode} · {accent} · {state} · {scale}%",
            ctx.host_version
        ))
    }
}

fn main() -> io::Result<()> {
    clim_plugin_sdk::serve_plugin("demo.hello", env!("CARGO_PKG_VERSION"), Example::default())
}
