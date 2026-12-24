use clim_plugin_sdk::{Activity, Field, Fields, HostContext, Plugin, Reply};
use std::io;

#[derive(Default)]
struct Example {
    host: Option<HostContext>,
    activity: Activity,
    count: u64,
    missed: u64,
}

impl Plugin for Example {
    fn context(&mut self, ctx: HostContext) -> io::Result<()> {
        if !ctx.granted("agent.activity") {
            self.activity = Activity::Idle;
            self.count = 0;
            self.missed = 0;
        }
        self.host = Some(ctx);
        Ok(())
    }
    fn events(&mut self, batch: clim_plugin_sdk::AgentEvents) -> io::Result<()> {
        self.count += batch.events.len() as u64;
        self.missed += batch.dropped;
        self.activity = batch.state;
        Ok(())
    }
    fn activity(&mut self, state: Activity) -> io::Result<()> {
        self.activity = state;
        Ok(())
    }
    fn command(&mut self, command: &str, settings: &Fields) -> io::Result<Reply> {
        let Some(ctx) = self.host.as_ref() else {
            return Ok("No host context".into());
        };
        let Some(ui) = &ctx.presentation else {
            return Ok("No presentation".into());
        };
        let zh = ui.locale == "zh-CN";
        let t = |cn, en| if zh { cn } else { en };
        if matches!(command, "actions" | "preferences" | "data" | "copy") {
            if !ctx.supports("host.services.v1") {
                return Ok(t("宿主服务不可用", "Host services unavailable").into());
            }
            return Ok(match command {
                "actions" => Reply::Menu,
                "preferences" => Reply::Settings,
                "data" => Reply::Storage,
                _ => Reply::Copy(format!(
                    "CLI-Manager {} · {}",
                    ctx.host_version, ctx.platform
                )),
            });
        }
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
            return Ok(format!("{mode} · {state}").into());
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
        let events = if ctx.supports("events.agent.v1") && ctx.granted("agent.activity") {
            if zh {
                format!(" · {} 个事件，遗漏 {}", self.count, self.missed)
            } else {
                format!(" · {} events, {} missed", self.count, self.missed)
            }
        } else {
            String::new()
        };
        Ok(format!(
            "{}{platform} · {mode} · {accent} · {state} · {scale}%{events}",
            ctx.host_version
        )
        .into())
    }
}

fn main() -> io::Result<()> {
    clim_plugin_sdk::serve_plugin("demo.hello", env!("CARGO_PKG_VERSION"), Example::default())
}
