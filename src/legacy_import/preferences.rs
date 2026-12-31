use super::*;
use serde_json::Value;

#[derive(Clone, Default)]
pub(super) struct Preferences {
    data: Value,
    custom: Vec<(String, PathBuf, bool)>,
    available: Option<[bool; Tool::SHELLS.len()]>,
    pub ignored: Value,
    pub invalid: bool,
}

fn hex(value: &Value) -> Option<u32> {
    let raw = value.as_str()?.trim().strip_prefix('#')?;
    (raw.len() == 6)
        .then(|| u32::from_str_radix(raw, 16).ok())
        .flatten()
}

fn number(value: &Value, min: u16, max: u16) -> Option<u16> {
    let n = u16::try_from(value.as_u64()?).ok()?;
    (min..=max).contains(&n).then_some(n)
}

fn flag(value: &Value, yes: &str, no: &str) -> Option<bool> {
    match value.as_str()? {
        s if s == yes => Some(true),
        s if s == no => Some(false),
        _ => None,
    }
}

impl Preferences {
    pub(super) fn read(mut map: serde_json::Map<String, Value>) -> Self {
        let ignored = map.remove("fileExplorerIgnoredPaths").unwrap_or_default();
        // 预览只保留映射字段，旧版还在同一文件保存了输入建议等无关的密钥。
        let mut data = serde_json::Map::new();
        for key in [
            "language",
            "uiTextColor",
            "fontSize",
            "fontFamily",
            "terminalTextColor",
            "terminalThemeMode",
            "terminalThemeName",
            "terminalScrollbackCustomEnabled",
            "terminalScrollbackRows",
            "confirmBeforeClosingTerminalTab",
            "terminalTabHoverInfoEnabled",
            "terminalSessionRestoreEnabled",
            "terminalSessionRestoreMode",
            "lowMemoryMode",
            "keyboardShortcuts",
            "terminalNewlineShortcut",
            "defaultShell",
            "terminalShellProfiles",
            "terminalBackground",
            "terminalSettingsSectionsExpanded",
            "sidebarSettingsSectionsExpanded",
            "workspaceLayout",
            "terminalPanelWidths",
            "terminalSidePanelMerged",
            "terminalSidePanelSingleOpen",
            "terminalSidePanelSkin",
            "workspanEnabled",
            "terminalLayoutLocked",
            "unsplitBehavior",
            "batchLaunchGroupInPane",
            "batchLaunchPaneDirection",
            "terminalPaneMarker",
            "terminalToolbarVisibility",
            "terminalToolbarOrder",
            "terminalStatsCardVisibility",
            "terminalStatsCardOrder",
            "systemResourceCardVisibility",
            "systemResourceCardOrder",
            "terminalStatusBarEnabled",
            "terminalStatusBarVisibility",
            "terminalStatusBarOrder",
            "historySidebarWidth",
            "historySmartTitle",
            "historyDetailSortDirections",
            "historySourceSettings",
            "claudeHookConfigDir",
            "codexHookConfigDir",
            "grokHookConfigDir",
            "hookPopupNotificationsEnabled",
            "hookPopupAutoCloseEnabled",
            "hookPopupAutoCloseSeconds",
            "hookSubagentSplitViewEnabled",
            "hookAcceptExternalEvents",
            "claudeHookBridgeEnabled",
            "codexHookBridgeEnabled",
            "kimiHookBridgeEnabled",
            "piHookBridgeEnabled",
            "grokHookBridgeEnabled",
            "antigravityHookBridgeEnabled",
            "systemNotificationsEnabled",
            "systemNotificationSoundPath",
            "suppressSystemNotificationsWhenFocused",
            "systemNotificationEvents",
            "taskbarAttentionEnabled",
            "taskbarAttentionMode",
            "taskbarAttentionFlashCount",
            "hookSettingsSectionsExpanded",
            "thirdPartyHookNotificationsEnabled",
            "thirdPartyHookTargets",
            "proxySettings",
        ] {
            if let Some(value) = map.remove(key).filter(|v| !v.is_null()) {
                data.insert(key.into(), value);
            }
        }
        let mut prefs = Self {
            data: Value::Object(data),
            ignored,
            ..Default::default()
        };
        if prefs.data["defaultShell"].is_string() {
            prefs.available = crate::terminal::available_shells(None);
        }
        for item in prefs
            .profiles()
            .filter(|p| p["kind"] == "custom")
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
        {
            let Some(path) = item["command"].as_str().map(PathBuf::from) else {
                continue;
            };
            if crate::terminal::check_shell_file(None, &path, Language::English).is_ok() {
                prefs.custom.push((
                    item["label"].as_str().unwrap_or_default().trim().to_owned(),
                    path,
                    item["enabled"] != false,
                ));
            } else {
                prefs.invalid = true;
            }
        }
        prefs
    }

    fn profiles(&self) -> impl Iterator<Item = &Value> {
        self.data["terminalShellProfiles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["platform"] == std::env::consts::OS)
    }

    pub(super) fn has_any(&self) -> bool {
        self.data.as_object().is_some_and(|m| !m.is_empty())
    }

    pub(super) fn custom_path(&self, raw: &str) -> Option<PathBuf> {
        self.custom
            .iter()
            .find(|(_, path, _)| same_path(path, Path::new(raw)))
            .map(|(_, path, _)| path.clone())
    }

    fn import_shells(&self, settings: &mut Settings, summary: &mut Summary) {
        let mut states = Vec::new();
        for (name, path, on) in &self.custom {
            let existing = custom_tool(settings, path);
            if let Some(tool) =
                existing.or_else(|| settings.add_custom_shell(name.clone(), path.clone()).ok())
            {
                states.push((tool, *on));
            } else {
                summary.skipped_settings += 1;
            }
        }
        for profile in self.profiles().filter(|p| p["kind"] == "known") {
            if let Some(cmd) = profile["command"].as_str()
                && let Ok((Some(shell), false)) = mapped_tool(cmd, ToolKind::Shell)
            {
                states.push((shell, profile["enabled"] != false));
            }
        }
        for &(tool, on) in &states {
            if on {
                settings.set_shell_enabled(tool, true);
            }
        }
        if let Some(cmd) = self.data["defaultShell"].as_str().and_then(nonempty) {
            let shell = custom_tool(settings, Path::new(cmd)).or_else(|| {
                let (Some(tool), false) = mapped_tool(cmd, ToolKind::Shell).ok()? else {
                    return None;
                };
                let index = Tool::SHELLS.iter().position(|t| *t == tool)?;
                self.available?[index].then_some(tool)
            });
            if let Some(shell) = shell
                .filter(|tool| settings.shell_enabled(*tool) && !states.contains(&(*tool, false)))
            {
                settings.shell = shell;
            } else {
                summary.skipped_settings += 1;
            }
        }
        for (tool, on) in states {
            if !on {
                settings.set_shell_enabled(tool, false);
            }
        }
    }

    pub(super) fn import_naming(
        &self,
        settings: &mut Settings,
        ids: &providers::Ids,
        summary: &mut Summary,
    ) {
        let raw = &self.data["historySmartTitle"];
        if !raw.is_object() {
            return;
        }
        let source = raw["providerId"].as_str().and_then(nonempty);
        let provider = source.and_then(|id| {
            let tool = raw["providerAppType"].as_str()?;
            ids.get(&(tool, id.to_owned())).copied()
        });
        if raw["enabled"] == true && source.is_some() && provider.is_none() {
            summary.skipped_preferences += 1;
            return;
        }
        match settings.import_history_naming(raw, provider) {
            Some(enabled) => summary.auto_naming = enabled,
            None => summary.skipped_preferences += 1,
        }
    }

    pub(super) fn apply(&self, settings: &mut Settings, summary: &mut Summary) {
        let data = &self.data;
        self.import_shells(settings, summary);
        let general = &mut settings.appearance.general;
        match data["language"].as_str() {
            Some("auto") => {
                general.auto_language = true;
                settings.lang = crate::platform::system_language();
            }
            Some(lang @ ("zh-CN" | "zh-TW" | "en-US")) => {
                general.auto_language = false;
                settings.lang = if lang == "en-US" {
                    Language::English
                } else {
                    Language::Chinese
                };
            }
            _ => {}
        }
        if let Some(rgb) = hex(&data["uiTextColor"]) {
            general.color = Some(rgb);
        } else if data["uiTextColor"] == "" {
            general.color = None;
        }
        if let Some(face) = data["fontFamily"].as_str().and_then(extract_legacy_ui_font) {
            general.mono_face = Some(face);
        }
        if let Some(size) = number(&data["fontSize"], 8, 32) {
            settings.font_size = size as u8;
        }
        if let Some(value) = flag(&data["terminalSessionRestoreMode"], "auto", "ask") {
            general.auto_restore_tabs = value;
        }
        if let Some(value) = data["terminalSessionRestoreEnabled"].as_bool() {
            general.restore_tabs = value;
        }
        let appearance = &mut settings.appearance;
        let term = &mut appearance.terminal;
        if !term.import_theme(
            data["terminalThemeMode"].as_str(),
            data["terminalThemeName"].as_str(),
        ) {
            summary.skipped_preferences += 1;
        }
        if let Some(rgb) = hex(&data["terminalTextColor"]) {
            term.import_foreground(Some(rgb));
        } else if data["terminalTextColor"] == "" {
            term.import_foreground(None);
        }
        if data["terminalScrollbackCustomEnabled"] != false
            && let Some(n) = number(&data["terminalScrollbackRows"], 1000, 50000)
        {
            term.scrollback = n.into();
        }
        term.import_sections(&data["terminalSettingsSectionsExpanded"]);
        let bg = &data["terminalBackground"];
        if bg["enabled"] == true {
            if let Some(path) = bg["imagePath"]
                .as_str()
                .map(PathBuf::from)
                .filter(|p| local_drive_metadata(p).is_some_and(|m| m.is_file()))
            {
                term.backdrop.import_image(
                    path,
                    number(&bg["opacity"], 0, 100).unwrap_or(50) as u8,
                    bg["fit"] == "contain",
                );
            } else {
                summary.skipped_preferences += 1;
            }
        }
        let splits = &mut appearance.splits;
        let marker = &data["terminalPaneMarker"];
        for (field, value) in [
            (
                &mut term.confirm_tab_close,
                &data["confirmBeforeClosingTerminalTab"],
            ),
            (&mut term.tab_hover, &data["terminalTabHoverInfoEnabled"]),
            (&mut appearance.low_memory, &data["lowMemoryMode"]),
            (
                &mut appearance.info_enabled,
                &data["terminalStatusBarEnabled"],
            ),
            (
                &mut appearance.subagent_split,
                &data["hookSubagentSplitViewEnabled"],
            ),
            (
                &mut appearance.sidebar.merged,
                &data["terminalSidePanelMerged"],
            ),
            (
                &mut appearance.sidebar.single,
                &data["terminalSidePanelSingleOpen"],
            ),
            (&mut splits.workspans, &data["workspanEnabled"]),
            (&mut splits.locked, &data["terminalLayoutLocked"]),
            (&mut splits.batch, &data["batchLaunchGroupInPane"]),
            (&mut splits.markers, &marker["enabled"]),
        ] {
            if let Some(v) = value.as_bool() {
                *field = v;
            }
        }
        if let Some(v) = flag(&data["unsplitBehavior"], "close", "merge") {
            splits.close_on_unsplit = v;
        }
        if let Some(v) = flag(&data["batchLaunchPaneDirection"], "vertical", "horizontal") {
            splits.batch_vertical = v;
        }
        if let Some(v) = flag(&marker["style"], "full", "tab-top") {
            splits.full_border = v;
        }
        for (field, key) in [
            (&mut splits.done_color, "doneColor"),
            (&mut splits.failed_color, "failedColor"),
            (&mut splits.attention_color, "attentionColor"),
        ] {
            if let Some(color) = hex(&marker[key]) {
                *field = color;
            }
        }
        appearance.import_panels(data);
        appearance.import_notifications(data);
        summary.skipped_preferences += appearance
            .import_shortcuts(&data["keyboardShortcuts"], &data["terminalNewlineShortcut"]);
        summary.skipped_preferences += appearance.notifications.targets.import_legacy(data);
        summary.skipped_preferences += settings.connections.import_proxy(&data["proxySettings"]);
        summary.skipped_preferences += settings.session_sources.import_locations(data);
        import_layout(settings, data);
    }
}

pub(super) fn custom_tool(settings: &Settings, path: &Path) -> Option<Tool> {
    settings
        .custom_shells
        .iter()
        .find(|s| same_path(&s.path, path))
        .map(|s| Tool::CustomShell(s.id))
}

fn import_layout(settings: &mut Settings, data: &Value) {
    let layout = &mut settings.workspace_layout;
    let raw = &data["workspaceLayout"];
    if let Some(v) = flag(&raw["projectSidebarSide"], "right", "left") {
        layout.sidebar_right = v;
    }
    if let Some(v) = flag(&raw["terminalSidePanelSide"], "left", "right") {
        layout.panel_left = v;
    }
    if let Some(v) = flag(&raw["workspanTabBarPosition"], "bottom", "top") {
        layout.tabs_bottom = v;
    }
    if let Some(v) = raw["terminalSidePanelVisible"].as_bool() {
        layout.panel_hidden = !v;
    }
    if let Some(v) = raw["workspanTabBarVisible"].as_bool() {
        layout.tabs_hidden = !v;
    }
    let widths = &mut settings.panel_widths;
    for (field, key, min) in [
        (&mut settings.right_width, "merged", 300),
        (&mut widths.stats, "stats", 203),
        (&mut widths.git, "git", 196),
        (&mut widths.files, "files", 220),
        (&mut widths.resources, "systemResources", 300),
        (&mut widths.providers, "providers", 320),
    ] {
        if let Some(n) = number(
            &data["terminalPanelWidths"][key],
            min,
            crate::model::SIDEBAR_MAX,
        ) {
            if key == "merged" {
                widths.merged_resized = true;
            }
            *field = n;
        }
    }
    if let Some(n) = number(&data["historySidebarWidth"], 240, 540) {
        settings.history_width = n;
    }
    for (index, key) in [
        (0, "conversation"),
        (1, "transcript"),
        (2, "timeline"),
        (5, "changes"),
        (6, "tools"),
        (7, "subtasks"),
    ] {
        if let Some(desc) = flag(
            &data["historyDetailSortDirections"][key],
            "descending",
            "ascending",
        ) {
            settings.history_descending =
                (settings.history_descending & !(1 << index)) | (u16::from(desc) << index);
        }
    }
}
