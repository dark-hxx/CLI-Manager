//! 按项目自己的配置启动终端：参数、环境变量和启动命令都在被控端取得，主控端不传也不知道。
use super::{
    AgentState,
    projects::{
        StoredProject,
        edit::is_cli,
        host::launch_profile,
        rules::{check_env, parse_args},
    },
};
use clim_plugin_sdk::bridge::RpcError;
use serde_json::json;
use std::sync::atomic::Ordering;

#[derive(Default)]
pub struct Launch {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// 终端就绪后输入一次。
    pub startup: Option<Vec<u8>>,
}

/// 取得项目的启动配置。桌面版要问宿主，会阻塞，调用时不要持锁。
pub fn prepare(state: &AgentState, id: &str, tool: &str) -> Result<Launch, RpcError> {
    let project = state
        .projects
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .find(id)
        .cloned();
    let Some(project) = project else {
        return Ok(Launch::default());
    };
    if !state.desktop.load(Ordering::Acquire) {
        return launch(&project, tool);
    }
    // 用户没有授权或宿主较旧时拿不到配置，仍按工具本身启动。
    let Some(host_id) = project.host_project_id.filter(|_| state.host.supported()) else {
        return Ok(Launch::default());
    };
    match state
        .host
        .call("project.launch", json!({ "projectId": host_id }))
    {
        Ok(reply) => launch(&launch_profile(&reply["project"]), tool),
        Err(_) => Ok(Launch::default()),
    }
}

fn launch(project: &StoredProject, tool: &str) -> Result<Launch, RpcError> {
    check_env(&project.env)?;
    let env = project
        .env
        .0
        .iter()
        .map(|(key, value)| {
            let value = if key.eq_ignore_ascii_case("PATH") {
                let inherited = crate::user_env::path().unwrap_or_default();
                merge_path(value, &inherited.to_string_lossy())
            } else {
                value.clone()
            };
            (key.clone(), value)
        })
        .collect();
    // 旧记录把纯终端的 Shell 也存在 `default_tool` 里。
    let default = project.default_tool.as_deref();
    let cli = default.filter(|t| is_cli(t));
    let shell = project.shell.as_deref().or(default);
    let args = if cli == Some(tool) {
        parse_args(&project.args)?
    } else {
        Vec::new()
    };
    let startup = (cli.is_none() && shell.is_none_or(|s| s == tool))
        .then(|| input(&project.startup_cmd, tool))
        .flatten();
    Ok(Launch { args, env, startup })
}

/// 与宿主 `src/terminal/options.rs` 相同：展开 PATH 占位符，没写时把原有 PATH 接在末尾。
fn merge_path(project: &str, inherited: &str) -> String {
    let separator = if cfg!(windows) { ';' } else { ':' };
    let mut raw = project.to_owned();
    for name in ["PATH", "Path", "path"] {
        raw = raw.replace(&format!("${{env:{name}}}"), "${PATH}");
        raw = raw.replace(&format!("$env:{name}"), "${PATH}");
    }
    let mut parts = Vec::new();
    let mut found = false;
    for part in raw.split(separator).map(str::trim) {
        if ["${PATH}", "$PATH", "%PATH%"]
            .iter()
            .any(|token| part.eq_ignore_ascii_case(token))
        {
            if !found {
                parts.push(inherited);
            }
            found = true;
        } else {
            parts.push(part);
        }
    }
    if !found {
        parts.push(inherited);
    }
    parts.retain(|part| !part.is_empty());
    parts.join(&separator.to_string())
}

/// 与宿主 `src/terminal/startup.rs` 相同：多行命令按 Shell 的续行规则拼成一次输入。
fn input(raw: &str, tool: &str) -> Option<Vec<u8>> {
    let escape = match tool {
        "cmd" => Some('^'),
        "powershell" | "pwsh" => Some('`'),
        "bash" | "zsh" | "sh" => Some('\\'),
        _ => return None,
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if !raw.contains(['\r', '\n']) {
        return Some(format!("{raw}\r").into_bytes());
    }
    let mut quote = None;
    let mut parts = Vec::new();
    for line in raw
        .lines()
        .flat_map(|line| line.split('\r'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if quote == Some('\'') {
                if c == '\'' {
                    if matches!(tool, "powershell" | "pwsh") && chars.peek() == Some(&c) {
                        chars.next();
                    } else {
                        quote = None;
                    }
                }
            } else if Some(c) == escape && (tool != "cmd" || quote.is_none()) {
                chars.next();
            } else if c == '"' {
                quote = if quote.is_none() { Some(c) } else { None };
            } else if c == '\'' && tool != "cmd" && quote.is_none() {
                quote = Some(c);
            }
        }
        let mut part = line;
        if let Some(tail @ ('^' | '`' | '\\')) = line.chars().next_back() {
            let prefix = &line[..line.len() - 1];
            let continued = if Some(tail) == escape {
                quote != Some('\'')
                    && !(tool == "cmd" && quote.is_some())
                    && line.chars().rev().take_while(|c| *c == tail).count() % 2 == 1
            } else {
                quote.is_none() && (prefix.is_empty() || prefix.ends_with(char::is_whitespace))
            };
            if continued {
                part = prefix.trim_end();
            }
        }
        if !part.is_empty() {
            parts.push(part);
        }
    }
    (!parts.is_empty()).then(|| format!("{}\r", parts.join(" ")).into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::projects::EnvVars;

    #[test]
    fn project_settings_apply_only_to_the_matching_tool() {
        let mut project = StoredProject {
            default_tool: Some("claude".into()),
            args: "--model 'opus 4'".into(),
            startup_cmd: "echo hi".into(),
            env: EnvVars([("DEMO".into(), "1".into())].into()),
            ..StoredProject::default()
        };
        let cli = launch(&project, "claude").unwrap();
        assert_eq!(cli.args, ["--model", "opus 4"]);
        assert_eq!(cli.env, [("DEMO".into(), "1".into())]);
        assert!(cli.startup.is_none());
        let other = launch(&project, "codex").unwrap();
        assert!(other.args.is_empty() && other.startup.is_none());
        assert_eq!(other.env.len(), 1);

        project.default_tool = None;
        project.shell = Some("bash".into());
        let shell = launch(&project, "bash").unwrap();
        assert_eq!(shell.startup.unwrap(), b"echo hi\r");
        assert!(launch(&project, "cmd").unwrap().startup.is_none());
    }

    #[test]
    fn multiline_commands_and_path_follow_the_local_rules() {
        assert_eq!(input("a && ^\n b", "cmd").unwrap(), b"a && b\r");
        assert_eq!(input(" \n ", "cmd"), None);
        let sep = if cfg!(windows) { ";" } else { ":" };
        assert_eq!(merge_path("x", "y"), format!("x{sep}y"));
        assert_eq!(merge_path(&format!("$PATH{sep}x"), "y"), format!("y{sep}x"));
    }
}
