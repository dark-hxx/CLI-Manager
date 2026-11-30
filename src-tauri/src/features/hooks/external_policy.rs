use serde_json::Value;
use std::fs;
use std::path::Path;

pub const HOOK_ACCEPT_EXTERNAL_EVENTS_KEY: &str = "hookAcceptExternalEvents";
const EXTERNAL_TAB_PREFIX: &str = "external:";
const SETTINGS_FILE_NAME: &str = "settings.json";

/// 判断标签 ID 是否为未绑定到托管 PTY 的合成外部标识（忽略前后空白及 ASCII 大小写）。
pub fn is_external_tab_id(tab_id: &str) -> bool {
    let trimmed = tab_id.trim();
    trimmed
        .get(..EXTERNAL_TAB_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(EXTERNAL_TAB_PREFIX))
}

/// 从指定设置文件读取是否接收外部终端 Hook；缺省、损坏或非布尔值一律 fail-closed 返回 false。
pub fn read_external_hook_events_enabled(settings_path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(settings_path) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    value
        .get(HOOK_ACCEPT_EXTERNAL_EVENTS_KEY)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// 从当前数据目录读取 `settings.json` 中的外部终端 Hook 策略开关，路径不可用时返回 false。
pub fn external_hook_events_enabled() -> bool {
    let Ok(data_dir) = crate::app_paths::cli_manager_data_dir() else {
        return false;
    };
    read_external_hook_events_enabled(&data_dir.join(SETTINGS_FILE_NAME))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    // 验证外部前缀识别覆盖大小写、前后空白，且不误伤托管 ID 或普通子串。
    fn detects_external_tab_id_prefix_case_insensitively() {
        assert!(is_external_tab_id("external:codex"));
        assert!(is_external_tab_id("external:codex:session-1"));
        assert!(is_external_tab_id("  EXTERNAL:claude:s1  "));
        assert!(is_external_tab_id("External:"));

        assert!(!is_external_tab_id(""));
        assert!(!is_external_tab_id("   "));
        assert!(!is_external_tab_id("39c6b972-c888-42c0-a739-cbabc32969ac"));
        assert!(!is_external_tab_id("my-external:1"));
        assert!(!is_external_tab_id("external"));
    }

    #[test]
    // 验证设置读取在缺失、损坏、类型不匹配与关闭时均返回 false，仅精确布尔 true 时放行。
    fn read_external_hook_events_enabled_is_fail_closed() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("settings.json");

        assert!(!read_external_hook_events_enabled(&path));

        fs::write(&path, "{not-json").unwrap();
        assert!(!read_external_hook_events_enabled(&path));

        fs::write(&path, "{}").unwrap();
        assert!(!read_external_hook_events_enabled(&path));

        fs::write(&path, r#"{"hookAcceptExternalEvents":false}"#).unwrap();
        assert!(!read_external_hook_events_enabled(&path));

        fs::write(&path, r#"{"hookAcceptExternalEvents":"true"}"#).unwrap();
        assert!(!read_external_hook_events_enabled(&path));

        fs::write(&path, r#"{"hookAcceptExternalEvents":true}"#).unwrap();
        assert!(read_external_hook_events_enabled(&path));
    }
}
