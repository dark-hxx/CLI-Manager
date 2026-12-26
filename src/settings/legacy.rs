//! 旧版使用字符串标识，GPUI 使用持久化编号。顺序变化不应改变字段含义。
use super::Appearance;
use serde_json::Value;

fn update_order(items: &mut [(usize, bool)], keys: &[&str], visible: &Value, order: &Value) {
    for (id, enabled) in items.iter_mut() {
        if let Some(key) = keys.get(*id).filter(|key| !key.is_empty())
            && let Some(value) = visible[*key].as_bool()
        {
            *enabled = value;
        }
    }
    if let Some(order) = order.as_array() {
        let mut rank = vec![usize::MAX; keys.len()];
        for (index, key) in order.iter().filter_map(Value::as_str).enumerate() {
            if !key.is_empty()
                && let Some(id) = keys.iter().position(|&k| k == key)
            {
                rank[id] = rank[id].min(index);
            }
        }
        items.sort_by_key(|(id, _)| rank.get(*id).copied().unwrap_or(usize::MAX));
    }
}

impl Appearance {
    pub(crate) fn import_panels(&mut self, data: &Value) {
        let side = &mut self.sidebar;
        if let Some(skin) = data["terminalSidePanelSkin"].as_str()
            && let Some(id) = [
                "terminal",
                "classic-terminal",
                "warm-paper",
                "sunrise",
                "linen",
                "latte",
            ]
            .iter()
            .position(|&key| key == skin)
        {
            side.skin = id;
        }
        for (field, key) in side.expanded.iter_mut().zip([
            "behavior",
            "panelSkin",
            "statsCards",
            "resourceCards",
            "toolbar",
        ]) {
            if let Some(value) = data["sidebarSettingsSectionsExpanded"][key].as_bool() {
                *field = value;
            }
        }
        let toolbar = &data["terminalToolbarVisibility"];
        for (field, key) in side.shortcuts.iter_mut().chain(&mut side.extra).zip([
            "templates",
            "fullscreen",
            "sessionHistory",
            "replay",
            "systemResources",
            "backgroundTasks",
        ]) {
            if let Some(value) = toolbar[key].as_bool() {
                *field = value;
            }
        }
        update_order(
            &mut self.rail,
            &["stats", "gitChanges", "files", "providers"],
            toolbar,
            &data["terminalToolbarOrder"],
        );
        if !self.rail.iter().any(|item| item.1) {
            self.rail[0].1 = true;
        }
        update_order(
            &mut side.stats,
            &[
                "session",
                "tokenUsage",
                "todayUsage",
                "tokenTrend",
                "modelContext",
                "tools",
                "agentCapabilities",
                "latestChanges",
            ],
            &data["terminalStatsCardVisibility"],
            &data["terminalStatsCardOrder"],
        );
        update_order(
            &mut side.resources,
            &[
                "system",
                "cpu",
                "memory",
                "network",
                "disk",
                "gpu",
                "processes",
            ],
            &data["systemResourceCardVisibility"],
            &data["systemResourceCardOrder"],
        );
        update_order(
            &mut self.info,
            &[
                "",
                "",
                "",
                "",
                "",
                "",
                "cpu",
                "memory",
                "appMemory",
                "",
                "",
                "netUp",
                "netDown",
                "diskRead",
                "diskWrite",
                "todayTokens",
                "todayCost",
                "claudeTokens",
                "codexTokens",
                "aiRunning",
                "aiAttention",
                "activeTabAi",
                "gpu",
                "vram",
            ],
            &data["terminalStatusBarVisibility"],
            &data["terminalStatusBarOrder"],
        );
    }

    pub(crate) fn import_notifications(&mut self, data: &Value) {
        self.notifications.import_preferences(data);
        if let Some(path) = data["systemNotificationSoundPath"]
            .as_str()
            .map(std::path::PathBuf::from)
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
            && crate::local_fs::local_drive_metadata(&path)
                .is_some_and(|m| m.is_file() && m.len() <= 8 * 1024 * 1024)
        {
            self.hook_sound = Some(path);
        }
    }
}
