//! Antigravity CLI 的额度只能由 agy 自己查询：运行内置的 `/usage`，不读取它的令牌。
//! 命令、额度分组与网关判断参照 cc-switch（MIT，Copyright (c) 2025 Jason Young）。
use super::{Failure, MAX_LOGIN, Period, Report, Tier, number, tier};
use crate::{connections::Connections, model::Tool, platform::plugin_process::Group};
use serde_json::Value;
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(30);
/// 更早的版本会把 `/usage` 当成提问发给模型，消耗额度。
const USAGE: [u32; 3] = [1, 1, 11];
/// 从这一版起可能接入共享服务，查询结束时不能牵连它。
const SERVER: [u32; 3] = [1, 6, 0];

pub(super) fn query(connections: &Connections) -> Result<Report, Failure> {
    if dirs::home_dir().is_some_and(|home| gateway(&home)) {
        return Err(Failure::Gateway);
    }
    let mut env = HashMap::new();
    connections
        .apply(Tool::Agy, &mut env)
        .map_err(|_| Failure::Proxy)?;
    // 固定的空目录，agy 不会读到任何项目的配置。
    let dir = crate::model::data_dir()
        .map_err(|_| Failure::Cli)?
        .join("agy-quota");
    std::fs::create_dir_all(&dir).map_err(|_| Failure::Cli)?;
    let program = locate(&dir, &mut env)?;
    let run = |args: &[&str]| {
        let mut command = Command::new(&program);
        command
            .args(args)
            .current_dir(&dir)
            .envs(&env)
            // 有密钥时 agy 改用按量付费，没有账号额度。
            .env_remove("GEMINI_API_KEY")
            .env_remove("GOOGLE_GEMINI_BASE_URL")
            .env_remove(crate::subagents::bridge::KEY);
        output(command, TIMEOUT)
    };
    let version = run(&["--version"])?;
    let version = version_of(&String::from_utf8_lossy(&version)).ok_or(Failure::Cli)?;
    if version < USAGE {
        return Err(Failure::Outdated);
    }
    let mut args = vec!["--output-format", "json", "--print", "/usage"];
    if version >= SERVER {
        args.insert(0, "--no-server");
    }
    let body = run(&args)?;
    parse(&serde_json::from_slice(&body).map_err(|_| Failure::Cli)?)
}

fn locate(dir: &Path, env: &mut HashMap<String, String>) -> Result<PathBuf, Failure> {
    #[cfg(windows)]
    let found = {
        let _ = env;
        let path = std::env::var_os("PATH").unwrap_or_default();
        crate::platform::shell::program_path(dir, Tool::Agy, &path)
    };
    #[cfg(target_os = "macos")]
    let found = crate::platform::shell::resolve_program(dir, Tool::Agy, env);
    #[cfg(not(any(windows, target_os = "macos")))]
    let found = {
        let _ = (dir, env);
        Err::<PathBuf, _>(())
    };
    found.map_err(|_| Failure::Missing)
}

/// 登录信息之外的网关账号没有套餐额度。
fn gateway(home: &Path) -> bool {
    let mut data = Vec::new();
    std::fs::File::open(home.join(".gemini/config/config.json"))
        .and_then(|f| f.take(MAX_LOGIN).read_to_end(&mut data))
        .is_ok()
        && serde_json::from_slice::<Value>(&data)
            .is_ok_and(|config| config["gateway"]["enabled"] == true)
}

fn version_of(text: &str) -> Option<[u32; 3]> {
    let mut parts = text
        .split_whitespace()
        .find(|word| word.starts_with(|c: char| c.is_ascii_digit()))?
        .split(['.', '-', '+'])
        .map(str::parse);
    Some([
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    ])
}

/// agy 会启动 MCP 等子进程，结束或超时后整组清理。标准错误可能含账号，不读取。
fn output(mut command: Command, timeout: Duration) -> Result<Vec<u8>, Failure> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let (mut child, group) = Group::spawn(&mut command).map_err(|_| Failure::Cli)?;
    let pipe = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut data = Vec::new();
        pipe.map(|p| p.take(MAX_LOGIN).read_to_end(&mut data));
        data
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(None) if start.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(status) => break status,
            Err(_) => break None,
        }
    };
    drop(group);
    let _ = child.wait();
    let data = reader.join().unwrap_or_default();
    if status.is_some_and(|s| s.success()) {
        Ok(data)
    } else {
        Err(Failure::Cli)
    }
}

fn parse(body: &Value) -> Result<Report, Failure> {
    if body["status"] != "SUCCESS" {
        return Err(Failure::Cli);
    }
    let groups = body["command"]["data"]["groups"]
        .as_array()
        .ok_or(Failure::Format)?;
    let window = |id: &str, group: &'static str, period: Period| {
        let bucket = groups
            .iter()
            .filter_map(|g| g["buckets"].as_array())
            .flatten()
            .find(|b| b["id"] == id)?;
        // 没有剩余比例表示未知，不当作满额。
        let left = number(&bucket["remaining_fraction"])?;
        Some(Tier {
            group: Some(group),
            ..tier(period, (1. - left) * 100., &bucket["reset_time"])
        })
    };
    let mut tiers = [
        window("gemini-5h", "Gemini", Period::FiveHour),
        window("gemini-weekly", "Gemini", Period::Week),
        window(
            "gemini-argon-wtu-weekly",
            "Gemini",
            Period::ModelWeek("Argon".into()),
        ),
        window("3p-5h", "Claude / GPT", Period::FiveHour),
        window("3p-weekly", "Claude / GPT", Period::Week),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    // 部分 Workspace 套餐只有说明，没有计量窗口。
    if tiers.is_empty() {
        return Err(Failure::NoPlan);
    }
    // 账号没有的模型组也会返回满额且不带重置时间，与从未使用无法区分；用过后再列出。
    let main = tiers[0].group;
    let used = tiers
        .iter()
        .filter(|t| t.used > 0. || t.resets.is_some())
        .map(|t| t.group)
        .collect::<Vec<_>>();
    tiers.retain(|t| t.group == main || used.contains(&t.group));
    Report::new(tiers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reply(buckets: Value) -> Value {
        json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": [
            {"name": "Claude and GPT models", "buckets": [
                {"id": "3p-5h", "remaining_fraction": 0}]},
            {"name": "Gemini Models", "buckets": buckets},
            {"name": "Notes"}
        ]}}})
    }

    #[test]
    fn groups_stay_apart_and_the_bar_shows_gemini() {
        let report = parse(&reply(json!([
            {"id": "gemini-weekly", "remaining_fraction": 0.6131, "reset_time": "2026-12-30T00:00:00Z"},
            {"id": "gemini-5h", "remaining_fraction": 0.7047, "reset_time": "2026-12-27T10:00:00Z"},
            {"id": "gemini-argon-wtu-weekly", "remaining_fraction": 1},
            {"id": "new-window", "remaining_fraction": 0.1}
        ])))
        .unwrap();
        let brief = |t: &Tier| (t.group.unwrap(), t.used.round() as i64, t.resets);
        assert_eq!(
            report.tiers.iter().map(brief).collect::<Vec<_>>(),
            [
                ("Gemini", 30, Some(1_798_365_600)),
                ("Gemini", 39, Some(1_798_588_800)),
                ("Gemini", 0, None),
                ("Claude / GPT", 100, None),
            ]
        );
        assert_eq!(
            report.main().into_iter().map(brief).collect::<Vec<_>>(),
            [
                ("Gemini", 30, Some(1_798_365_600)),
                ("Gemini", 39, Some(1_798_588_800)),
            ]
        );
    }

    #[test]
    fn untouched_extra_groups_are_hidden_until_used() {
        let groups = |gemini: Value, others: Value| {
            let bucket = |id: &str, left: &Value| json!({"id": id, "remaining_fraction": left});
            let body = json!({"status": "SUCCESS", "command": {"data": {"groups": [
                {"buckets": [bucket("gemini-5h", &gemini), bucket("gemini-weekly", &gemini)]},
                {"buckets": [bucket("3p-5h", &others), bucket("3p-weekly", &json!(1))]}
            ]}}});
            let report = parse(&body).unwrap();
            report
                .tiers
                .iter()
                .map(|t| t.group.unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(groups(json!(0.5), json!(1)), ["Gemini"; 2]);
        // 首个组未使用也保留；附加组用过任一窗口就整组列出。
        assert_eq!(groups(json!(1), json!(1)), ["Gemini"; 2]);
        assert_eq!(
            groups(json!(1), json!(0.9)),
            ["Gemini", "Gemini", "Claude / GPT", "Claude / GPT"]
        );
        // 没有 Gemini 数据时，仅有的组照常显示。
        assert_eq!(groups(Value::Null, json!(1)), ["Claude / GPT"; 2]);
    }

    #[test]
    fn missing_amounts_and_failed_runs_are_never_reported_as_quota() {
        let unknown = parse(&reply(json!([{"id": "gemini-5h"}]))).unwrap();
        assert_eq!(unknown.tiers.len(), 1);
        let informational = json!({"status": "SUCCESS", "command": {"data": {"groups": [
            {"name": "Shared pool", "buckets": []}]}}});
        assert_eq!(parse(&informational), Err(Failure::NoPlan));
        assert_eq!(parse(&json!({"status": "ERROR"})), Err(Failure::Cli));
        assert_eq!(parse(&json!({"status": "SUCCESS"})), Err(Failure::Format));
    }

    #[test]
    fn versions_and_gateway_decide_whether_to_run() -> std::io::Result<()> {
        assert_eq!(version_of("1.6.4\r\n"), Some([1, 6, 4]));
        assert_eq!(version_of("agy 1.1.9-beta"), Some([1, 1, 9]));
        assert!(version_of("1.1.9").unwrap() < USAGE && version_of("1.10.0").unwrap() > SERVER);
        assert_eq!(version_of("unknown"), None);
        let home = tempfile::tempdir()?;
        assert!(!gateway(home.path()));
        let dir = home.path().join(".gemini/config");
        std::fs::create_dir_all(&dir)?;
        for on in [true, false] {
            let text = json!({"gateway": {"enabled": on}}).to_string();
            std::fs::write(dir.join("config.json"), text)?;
            assert_eq!(gateway(home.path()), on);
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn a_stuck_process_tree_is_stopped_at_the_deadline() {
        let script = |text: &str| {
            let mut command = Command::new("cmd.exe");
            command.args(["/D", "/C", text]);
            command
        };
        let text = output(script("echo ok"), TIMEOUT).unwrap();
        assert_eq!(String::from_utf8_lossy(&text).trim(), "ok");
        assert_eq!(output(script("exit 3"), TIMEOUT), Err(Failure::Cli));
        // 孙进程继承了标准输出，只结束直接子进程会一直等下去。
        let start = Instant::now();
        let stuck = script("ping -n 30 127.0.0.1");
        assert_eq!(output(stuck, Duration::from_millis(500)), Err(Failure::Cli));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    #[ignore = "runs the installed agy with the signed-in account"]
    fn live_agy_usage() {
        let report = query(&Connections::default()).unwrap();
        for t in &report.tiers {
            println!("{:?} {:?} {:.1}% {:?}", t.group, t.period, t.used, t.resets);
        }
        assert_eq!(report.main().len(), 2);
    }
}
