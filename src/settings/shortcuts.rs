use super::{Appearance, Section};
use crate::model::Tool;
use crate::{
    find::Line,
    style::*,
    workspace::{Page, Workspace},
};
use alacritty_terminal::term::TermMode;
use gpui::{
    ClipboardItem, Context, Div, FontWeight, Keystroke, MouseButton, div, prelude::*, px, rgb,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// Stable command IDs match the original bindings, not their positions in the filtered list.
const COMMANDS: &[(&str, &str, &str)] = &[
    ("c", "复制终端选区", "Copy terminal selection"),
    (
        "v",
        "粘贴到终端（默认多行加单引号）",
        "Paste in terminal (quote multiple lines by default)",
    ),
    (
        "copy-ai",
        "复制 AI 路径（文件树或预览）",
        "Copy AI path (tree or preview)",
    ),
    ("t", "新建终端", "New terminal"),
    ("prev", "上一个标签", "Previous tab"),
    ("next", "下一个标签", "Next tab"),
    ("palette", "命令面板", "Command palette"),
    ("templates", "命令模板", "Command templates"),
    ("sessions", "历史会话", "Session history"),
    ("fullscreen", "终端全屏", "Toggle fullscreen"),
    ("top", "滚动到顶部", "Scroll to top"),
    ("bottom", "滚动到底部", "Scroll to bottom"),
    ("up", "终端向上翻页", "Terminal page up"),
    ("down", "终端向下翻页", "Terminal page down"),
    ("d", "分屏或取消分屏", "Split / unsplit"),
    ("w", "关闭当前会话", "Close focused session"),
    ("f", "查找终端内容", "Find in terminal"),
    ("b", "显示或隐藏侧栏", "Toggle sidebar"),
    ("e", "浏览文件", "Explorer"),
    ("g", "Git 变更", "Git changes"),
    ("p", "切换供应商", "Providers"),
    ("h", "启动记录", "Recent launches"),
];

const FIXED: &[(&str, &str, &str)] = &[
    #[cfg(target_os = "macos")]
    (
        "Cmd + C",
        "终端：复制并清除选区",
        "Terminal: copy and clear selection",
    ),
    #[cfg(target_os = "macos")]
    ("Ctrl + C", "终端：中断", "Terminal: interrupt"),
    #[cfg(target_os = "macos")]
    (
        "Ctrl + F / V",
        "终端：查找 / 粘贴",
        "Terminal: find / paste",
    ),
    #[cfg(not(target_os = "macos"))]
    (
        "Ctrl + C",
        "终端：有选区时复制并取消选中，否则中断",
        "Terminal: copy and clear selection, otherwise interrupt",
    ),
    (
        "Ctrl + A",
        "终端：选中当前输入",
        "Terminal: select current input",
    ),
    (
        "Shift + ← / →",
        "扩展输入选区（Codex 交给 CLI）",
        "Extend input selection (passed to Codex)",
    ),
    (
        "← / →",
        "收起键盘输入选区",
        "Collapse keyboard input selection",
    ),
    (
        "Backspace / Delete",
        "删除选中的输入内容",
        "Delete selected input",
    ),
    ("Ctrl + V", "粘贴", "Paste"),
    ("Alt + V", "终端：粘贴图片", "Terminal: paste image"),
    ("Ctrl + O", "打开项目目录", "Open project"),
    (
        "Ctrl + Shift + 1 / 2",
        "启动 Codex / Claude Code",
        "Start Codex / Claude Code",
    ),
    ("Ctrl + Tab", "切换标签", "Cycle tabs"),
    (
        "Mouse 4 / 5",
        "鼠标侧键：上一个 / 下一个标签",
        "Mouse back / forward: previous / next tab",
    ),
    ("Alt + ← / → / ↑ / ↓", "切换焦点分屏", "Focus pane"),
    (
        "Ctrl + + / − / 0",
        "放大 / 缩小 / 还原字号",
        "Zoom in / out / reset",
    ),
    ("Ctrl + 1 … 9", "切换项目", "Switch project"),
    (
        "Enter / Shift + Enter",
        "查找时：较早 / 较新",
        "In search: older / newer",
    ),
    (
        "Ctrl + F / Enter",
        "供应商管理：搜索 / 查看首个结果",
        "Providers: search / open first match",
    ),
    (
        "Alt + ↑ / ↓",
        "供应商目录：移动选中的供应商",
        "Providers: move selected item",
    ),
    (
        "Alt + ↓",
        "终端设置：展开默认 Shell 列表",
        "Terminal settings: open shell list",
    ),
    (
        "F4",
        "终端表单：选择 Shell",
        "Terminal form: choose a shell",
    ),
    (
        "Ctrl + N / Ctrl + S",
        "命令模板：新建 / 保存",
        "Templates: new / save",
    ),
    (
        "Ctrl + I",
        "模型价格：粘贴导入",
        "Model pricing: paste table",
    ),
    (
        "Tab / ↑ / ↓",
        "Git 日志：切换搜索框 / 选择提交",
        "Git log: switch search / select commit",
    ),
    (
        "Ctrl + , / Esc",
        "打开设置 / 返回工作台",
        "Settings / return to workspace",
    ),
];

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Shortcuts(BTreeMap<String, String>);

// 保留旧 v7 的单字母表。新增组合或显式清空放在可选字段，旧程序能忽略该字段。
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct ShortcutOptions {
    newline: Newline,
    bindings: BTreeMap<String, String>,
    // 1.3.5 校验 bindings 的键名，不能直接往旧表加动作。
    #[serde(skip_serializing_if = "Option::is_none")]
    copy_ai: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    palette: Option<String>,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Newline {
    #[default]
    Shift,
    Ctrl,
    Alt,
}

fn letter(key: &str) -> bool {
    key.len() == 1 && key.as_bytes()[0].is_ascii_lowercase()
}

fn default_binding(id: &str) -> &str {
    match id {
        "w" => "ctrl-w",
        "b" => "ctrl-b",
        "f" => "ctrl-f",
        "sessions" => "ctrl-k",
        "palette" => "ctrl-p",
        "copy-ai" => "alt-p",
        "prev" => "alt-left",
        "next" => "alt-right",
        "top" => "ctrl-home",
        "bottom" => "ctrl-end",
        "up" => "pageup",
        "down" => "pagedown",
        "fullscreen" => "f11",
        "templates" => "",
        _ => id,
    }
}

// 新默认组合若已被旧配置占用，保留自定义动作，让默认项沿用旧组合或保持未设置。
fn previous_default(id: &str) -> Option<&str> {
    match id {
        "w" | "b" | "f" => Some(id),
        "top" => Some("shift-home"),
        "bottom" => Some("shift-end"),
        "up" => Some("shift-pageup"),
        "down" => Some("shift-pagedown"),
        "sessions" | "palette" | "copy-ai" => Some(""),
        _ => None,
    }
}

fn terminal_reserved(combo: &str) -> bool {
    matches!(combo, "ctrl-c" | "ctrl-a" | "alt-v")
}

// 文件树和预览先于全局按键处理，不能覆盖此处已有的新建、搜索、重命名、编辑和导航。
fn reserved_file_key(combo: &str) -> bool {
    matches!(
        combo,
        "alt-n" | "alt-shift-n" | "alt-f" | "alt-shift-f" | "ctrl-f" | "ctrl-e"
    ) || matches!(combo.rsplit('-').next(), Some("f2" | "home" | "end"))
}

const MAC: bool = cfg!(target_os = "macos");
const PRIMARY: &str = if MAC { "Cmd" } else { "Ctrl" };
const OPTION: &str = if MAC { "Option" } else { "Alt" };

fn display(combo: &str) -> String {
    if letter(combo) {
        return format!("{PRIMARY}+Shift+{}", combo.to_ascii_uppercase());
    }
    combo
        .split('-')
        .map(|part| match part {
            "ctrl" => PRIMARY.to_owned(),
            "alt" => OPTION.to_owned(),
            "shift" => "Shift".to_owned(),
            "pageup" => "PageUp".to_owned(),
            "pagedown" => "PageDown".to_owned(),
            "home" => "Home".to_owned(),
            "end" => "End".to_owned(),
            "left" => "←".to_owned(),
            "right" => "→".to_owned(),
            _ => part.to_ascii_uppercase(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn supported(combo: &str) -> bool {
    if letter(combo) || combo.is_empty() {
        return true;
    }
    let (prefix, name) = combo.rsplit_once('-').unwrap_or(("", combo));
    if prefix.is_empty() && combo != name {
        return false;
    }
    if letter(name) {
        return matches!(prefix, "ctrl" | "alt" | "alt-shift")
            && !matches!(combo, "ctrl-o" | "ctrl-v");
    }
    if matches!(name, "left" | "right") {
        return matches!(prefix, "ctrl" | "alt" | "shift");
    }
    if matches!(name, "home" | "end" | "pageup" | "pagedown") {
        return matches!(
            prefix,
            "" | "ctrl" | "alt" | "shift" | "ctrl-shift" | "alt-shift"
        );
    }
    matches!(
        name,
        "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8" | "f9" | "f10" | "f11" | "f12"
    ) && matches!(
        prefix,
        "" | "ctrl" | "alt" | "shift" | "ctrl-shift" | "alt-shift"
    ) && combo != "alt-f4"
}

fn recorded(key: &Keystroke) -> Option<String> {
    let m = key.modifiers;
    if m.platform || (m.control && m.alt) {
        return None;
    }
    let name = key.key.to_ascii_lowercase();
    let combo = if m.control && m.shift && letter(&name) {
        name
    } else {
        if !m.control && !m.alt && letter(&name) {
            return None;
        }
        let prefix = if m.control {
            "ctrl-"
        } else if m.alt {
            "alt-"
        } else {
            ""
        };
        let shift = if m.shift { "shift-" } else { "" };
        format!("{prefix}{shift}{name}")
    };
    (!combo.is_empty() && supported(&combo)).then_some(combo)
}

impl Shortcuts {
    pub(crate) fn valid(&self) -> bool {
        // v7 表只记录 Ctrl+Shift+字母，仍按原来的默认字母校验，避免受新版默认值影响。
        self.0.iter().all(|(id, key)| {
            letter(id)
                && letter(key)
                && COMMANDS.iter().any(|cmd| cmd.0 == id)
                && !COMMANDS.iter().any(|&(other, _, _)| {
                    other != id && self.0.get(other).map_or(other, String::as_str) == key
                })
        })
    }

    fn binding<'a>(&'a self, id: &'a str) -> &'a str {
        self.0
            .get(id)
            .map(String::as_str)
            .unwrap_or_else(|| default_binding(id))
    }
}

impl ShortcutOptions {
    pub(super) fn empty(&self) -> bool {
        self.newline == Newline::Shift
            && self.bindings.is_empty()
            && self.copy_ai.is_none()
            && self.palette.is_none()
    }

    fn binding<'a>(&'a self, old: &'a Shortcuts, id: &'a str) -> &'a str {
        let explicit = match id {
            "copy-ai" => self.copy_ai.as_deref(),
            "palette" => self.palette.as_deref(),
            _ => self
                .bindings
                .get(id)
                .or_else(|| old.0.get(id))
                .map(String::as_str),
        };
        if let Some(value) = explicit {
            return value;
        }
        let default = default_binding(id);
        if let Some(previous) = previous_default(id)
            && self
                .bindings
                .values()
                .chain(&self.copy_ai)
                .chain(&self.palette)
                .any(|v| v == default)
        {
            return previous;
        }
        default
    }

    fn conflict(&self, old: &Shortcuts, id: &str) -> Option<usize> {
        let value = self.binding(old, id);
        COMMANDS.iter().position(|&(key, _, _)| {
            !value.is_empty() && key != id && self.binding(old, key) == value
        })
    }

    pub(super) fn valid(&self, old: &Shortcuts) -> bool {
        self.copy_ai
            .as_deref()
            .is_none_or(|combo| supported(combo) && !reserved_file_key(combo))
            && self.palette.as_deref().is_none_or(supported)
            && self.bindings.iter().all(|(id, value)| {
                !matches!(id.as_str(), "copy-ai" | "palette")
                    && COMMANDS.iter().any(|cmd| cmd.0 == id)
                    && supported(value)
            })
            && COMMANDS
                .iter()
                .all(|&(id, _, _)| self.conflict(old, id).is_none())
    }

    fn set(&mut self, id: &str, value: Option<String>) {
        match id {
            "copy-ai" => self.copy_ai = value,
            "palette" => self.palette = value,
            _ => {
                if let Some(value) = value {
                    self.bindings.insert(id.into(), value);
                } else {
                    self.bindings.remove(id);
                }
            }
        }
    }

    fn assign(&mut self, old: &Shortcuts, updates: &[(&str, &str)]) -> Result<(), usize> {
        let mut next = self.clone();
        // 迁移时才让位。录制时以界面当前显示的组合校验，不静默挤掉其他动作。
        for &(id, _, _) in COMMANDS {
            if previous_default(id).is_some() {
                next.set(id, Some(self.binding(old, id).to_owned()));
            }
        }
        for &(id, combo) in updates {
            next.set(id, Some(combo.to_owned()));
        }
        for &(id, _) in updates {
            if let Some(other) = next.conflict(old, id) {
                return Err(other);
            }
        }
        for &(id, _, _) in COMMANDS {
            if next.binding(old, id) == old.binding(id) {
                // 旧版仍使用原默认值；若该组合已分配给其他动作，保存显式覆盖以便回退。
                if let Some(previous) = previous_default(id)
                    && !previous.is_empty()
                    && next
                        .bindings
                        .values()
                        .chain(&next.copy_ai)
                        .any(|v| v == previous)
                {
                    continue;
                }
                next.set(id, None);
            }
        }
        *self = next;
        Ok(())
    }
}

impl Appearance {
    pub(crate) fn import_shortcuts(
        &mut self,
        map: &serde_json::Value,
        newline: &serde_json::Value,
    ) -> usize {
        self.key_options.newline = match newline.as_str() {
            Some("Shift+Enter") => Newline::Shift,
            Some("Ctrl+Enter") => Newline::Ctrl,
            Some("Alt+Enter") => Newline::Alt,
            _ => self.key_options.newline,
        };
        let mut skipped = 0;
        let mut updates = Vec::new();
        for (name, id) in [
            ("newTerminal", "t"),
            ("closeTerminal", "w"),
            ("nextTab", "next"),
            ("prevTab", "prev"),
            ("commandPalette", "palette"),
            ("sessionHistory", "sessions"),
            ("copyAi", "copy-ai"),
            ("copyTerminalSelection", "c"),
            ("scrollToTop", "top"),
            ("scrollToBottom", "bottom"),
            ("pageUp", "up"),
            ("pageDown", "down"),
            ("toggleSidebar", "b"),
            ("toggleTerminalFullscreen", "fullscreen"),
        ] {
            let Some(value) = map[name].as_str() else {
                continue;
            };
            let mut combo = value
                .trim()
                .to_ascii_lowercase()
                .replace('+', "-")
                .replace("arrowright", "right")
                .replace("arrowleft", "left");
            if letter(&combo) {
                skipped += 1;
                continue;
            }
            if let Some(key) = combo.strip_prefix("ctrl-shift-").filter(|key| letter(key)) {
                combo = key.to_owned();
            }
            if !supported(&combo)
                || terminal_reserved(&combo)
                || id == "copy-ai" && reserved_file_key(&combo)
            {
                skipped += 1;
                continue;
            }
            updates.push((id, combo));
        }
        // 一次提交全部按键以支持两项互换。冲突项恢复原值，再检查受影响的按键。
        while !updates.is_empty() {
            let mut next = self.key_options.clone();
            for (id, value) in &updates {
                next.set(id, Some(value.clone()));
            }
            let before = updates.len();
            updates.retain(|(id, _)| next.conflict(&self.shortcuts, id).is_none());
            skipped += before - updates.len();
            if before == updates.len() {
                if next.valid(&self.shortcuts) {
                    self.key_options = next;
                } else {
                    skipped += before;
                }
                break;
            }
        }
        skipped
    }

    fn binding<'a>(&'a self, id: &'a str) -> &'a str {
        self.key_options.binding(&self.shortcuts, id)
    }

    pub(crate) fn shortcut_action(&self, key: &Keystroke, terminal: bool) -> Option<&'static str> {
        let m = key.modifiers;
        if !m.control
            && !m.alt
            && !m.shift
            && !key.key.starts_with('f')
            && !matches!(key.key.as_str(), "home" | "end" | "pageup" | "pagedown")
        {
            return None;
        }
        // Shift+左右始终留给终端选区或 CLI（例如 Codex 的排队问题）。
        if terminal
            && m.shift
            && !m.control
            && !m.alt
            && matches!(key.key.as_str(), "left" | "right")
        {
            return None;
        }
        let combo = recorded(key)?;
        if terminal && terminal_reserved(&combo) {
            return None;
        }
        COMMANDS
            .iter()
            .find(|&&(id, _, _)| (!terminal || id != "copy-ai") && self.binding(id) == combo)
            .map(|c| c.0)
    }

    // 仅接管直接启动的 AI CLI 中带一个修饰键的 Enter；普通 Enter 与 Shell 仍走原协议。
    pub(crate) fn composer_newline(
        &self,
        key: &Keystroke,
        tool: Tool,
        mode: TermMode,
    ) -> Option<&'static [u8]> {
        if key.key != "enter" || key.modifiers.platform || !Tool::CLIS.contains(&tool) {
            return None;
        }
        let m = key.modifiers;
        let modifier = match (m.shift, m.control, m.alt) {
            (true, false, false) => Newline::Shift,
            (false, true, false) => Newline::Ctrl,
            (false, false, true) => Newline::Alt,
            _ => return None,
        };
        let escape = matches!(tool, Tool::Codex | Tool::Grok);
        if modifier != self.key_options.newline {
            // 未选择的 Enter 不应降级成提交。Codex/Grok 本身接受 Alt+Enter。
            return Some(if modifier == Newline::Alt && escape {
                b"\x1b\r"
            } else {
                b""
            });
        }
        Some(if escape {
            b"\x1b\r"
        } else if mode
            .intersects(TermMode::REPORT_ALL_KEYS_AS_ESC | TermMode::DISAMBIGUATE_ESC_CODES)
        {
            b"\x1b[13;2u"
        } else {
            b"\n"
        })
    }
}

fn matches_query(query: &str, zh: &str, en: &str, chord: &str) -> bool {
    let query = query
        .to_lowercase()
        .replace(' ', "")
        .replace("arrowleft", "←")
        .replace("arrowright", "→")
        .replace("+left", "+←")
        .replace("+right", "+→");
    query.is_empty()
        || [zh, en, chord]
            .iter()
            .any(|s| s.to_lowercase().replace(' ', "").contains(&query))
}

impl Workspace {
    pub(crate) fn shortcut_tip(&self, id: &str, label: &str) -> String {
        let chord = self.shortcut_label(id);
        if chord.is_empty() {
            return label.to_owned();
        }
        format!("{label}  {chord}")
    }

    pub(crate) fn shortcut_label(&self, id: &str) -> String {
        display(self.prefs.appearance.binding(id))
    }

    fn shortcuts_active(&self) -> bool {
        self.page == Page::Settings && self.section == Section::Shortcuts
    }

    pub(crate) fn preference_insert(&mut self, input: &str) -> bool {
        if !self.shortcuts_active() || !self.preferences.searching_key {
            return false;
        }
        self.preferences.shortcut_search.insert(input, 120);
        true
    }

    fn record_shortcut(&mut self, index: usize, cx: &mut Context<Self>) {
        self.preferences.searching_key = false;
        self.preferences.recording = Some(index);
        self.preedit.clear();
        cx.notify();
    }

    fn bind_shortcuts(&mut self, updates: &[(&str, &str)], cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        let prefs = &mut self.prefs.appearance;
        match prefs.key_options.assign(&prefs.shortcuts, updates) {
            Ok(()) => {
                self.preferences.recording = None;
                self.preferences.searching_key = false;
                self.preedit.clear();
                self.save_provider_change(self.t("快捷键已更新", "Shortcut updated").into(), cx);
            }
            Err(index) => {
                let (_, zh, en) = COMMANDS[index];
                self.show(
                    format!(
                        "{}: {}",
                        self.t("快捷键已占用", "Already assigned"),
                        self.t(zh, en)
                    ),
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub(crate) fn preference_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.shortcuts_active() {
            return false;
        }
        let name = key.key.as_str();
        let m = key.modifiers;
        if let Some(index) = self.preferences.recording {
            if matches!(name, "ctrl" | "control" | "shift" | "alt") {
                return true;
            }
            if name == "escape" {
                self.preferences.recording = None;
            } else if let Some(combo) = recorded(key) {
                let id = COMMANDS[index].0;
                if terminal_reserved(&combo) {
                    self.show(
                        self.t(
                            "终端已保留此快捷键，请选择其他组合",
                            "Reserved by the terminal. Choose another shortcut.",
                        ),
                        cx,
                    );
                } else if id == "copy-ai" && reserved_file_key(&combo) {
                    self.show(
                        self.t(
                            "文件面板已占用此快捷键",
                            "Shortcut in use by the file panel",
                        ),
                        cx,
                    );
                } else {
                    self.bind_shortcuts(&[(id, &combo)], cx);
                }
            } else {
                self.show(
                    self.t(
                        if MAC {
                            "请用 Cmd / Option + 字母、功能键或导航键。Esc 取消。"
                        } else {
                            "请用 Ctrl / Alt + 字母、功能键或导航键。Esc 取消。"
                        },
                        if MAC {
                            "Use Cmd / Option + a letter, function or navigation keys. Esc cancels."
                        } else {
                            "Use Ctrl / Alt + a letter, function or navigation keys. Esc cancels."
                        },
                    ),
                    cx,
                );
            }
            cx.notify();
            return true;
        }
        let line = &mut self.preferences.shortcut_search;
        let ctrl = m.control && !m.alt && !m.shift;
        if (ctrl && name == "f") || (name == "tab" && !self.preferences.searching_key) {
            self.preferences.searching_key = true;
            line.all = !line.query.is_empty();
        } else if self.preferences.searching_key {
            match name {
                "escape" => {
                    *line = Line::default();
                    self.preferences.searching_key = false;
                }
                "tab" => self.preferences.searching_key = false,
                "enter" => {
                    let shortcuts = &self.prefs.appearance;
                    if let Some(index) = COMMANDS.iter().position(|&(id, zh, en)| {
                        matches_query(&line.query, zh, en, &display(shortcuts.binding(id)))
                    }) {
                        self.record_shortcut(index, cx);
                    }
                }
                "a" if ctrl => line.all = !line.query.is_empty(),
                "v" if ctrl => self.paste(cx),
                "c" if ctrl && line.all => {
                    cx.write_to_clipboard(ClipboardItem::new_string(line.query.clone()))
                }
                "left" | "right" | "home" | "end" | "backspace" | "delete" => line.edit(name),
                _ => return m.control,
            }
        } else {
            return false;
        }
        cx.notify();
        true
    }

    fn shortcut_behavior(&self, p: Theme, cx: &Context<Self>) -> Div {
        let settings = &self.prefs.appearance;
        let mut newline = row()
            .p(px(3.))
            .gap(px(2.))
            .bg(rgb(p.bg))
            .rounded_md()
            .flex_none();
        for (i, (modifier, label)) in [
            (Newline::Shift, "Shift + Enter"),
            (Newline::Ctrl, "Ctrl + Enter"),
            (
                Newline::Alt,
                if MAC { "Option + Enter" } else { "Alt + Enter" },
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let active = modifier == settings.key_options.newline;
            newline = newline.child(
                p.button(("newline", i), label)
                    .h(px(28.))
                    .px(px(9.))
                    .text_size(px(12.))
                    .when(!active, |el| {
                        el.bg(rgb(p.bg))
                            .border_color(rgb(p.bg))
                            .text_color(rgb(p.sub))
                    })
                    .when(active, |el| {
                        el.bg(rgb(p.active))
                            .border_color(rgb(p.primary))
                            .text_color(rgb(p.accent))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if !active && ui.provider_writable(cx) {
                            ui.preferences.recording = None;
                            ui.preferences.searching_key = false;
                            ui.preedit.clear();
                            ui.prefs.appearance.key_options.newline = modifier;
                            ui.save_provider_change(
                                ui.t("换行快捷键已更新", "Newline shortcut updated").into(),
                                cx,
                            );
                            cx.notify();
                        }
                    })),
            );
        }
        let mut tabs = row().gap(px(5.)).flex_none();
        let mut custom = true;
        for (i, (label, prev, next)) in [
            (
                if MAC {
                    "Option + ← / →"
                } else {
                    "Alt + ← / →"
                },
                "alt-left",
                "alt-right",
            ),
            (
                if MAC {
                    "Cmd + ← / →"
                } else {
                    "Ctrl + ← / →"
                },
                "ctrl-left",
                "ctrl-right",
            ),
            ("Shift + ← / →", "shift-left", "shift-right"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = settings.binding("prev") == prev && settings.binding("next") == next;
            custom &= !active;
            tabs = tabs.child(
                p.button(("tab-pair", i), label)
                    .h(px(29.))
                    .px(px(9.))
                    .text_size(px(12.))
                    .when(active, |el| {
                        el.bg(rgb(p.active))
                            .border_color(rgb(p.primary))
                            .text_color(rgb(p.accent))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if !active {
                            ui.bind_shortcuts(&[("prev", prev), ("next", next)], cx)
                        }
                    })),
            );
        }
        let block = |title: &'static str, desc: &'static str, controls: Div| {
            row()
                .flex_wrap()
                .gap(px(10.))
                .py(px(13.))
                .justify_between()
                .flex_none()
                .child(
                    col()
                        .flex_1()
                        .min_w(px(219.))
                        .gap(px(4.))
                        .child(text(title, 14., p.text).font_weight(FontWeight::MEDIUM))
                        .child(text(desc, 12., p.muted).line_height(px(18.))),
                )
                .child(controls)
        };
        let newline_hint=self.t(
            "用于 AI CLI 输入换行，支持增强键盘模式。单按 Enter 行为不变。",
            "Insert a newline in AI CLIs, including enhanced keyboard mode. Plain Enter is unchanged."
        );
        let tabs_hint=self.t(
            if MAC { "鼠标侧键也可切换标签。Shift + 左右保留给终端，Option + 方向键优先切换窗格。" } else { "也可用鼠标后退 / 前进侧键切换标签。Shift + 左右保留给终端，分屏时 Alt + 方向键优先切换窗格。" },
            if MAC { "Mouse back/forward also switches tabs. Shift+arrows stay with the terminal. Option+arrows prioritize split panes." } else { "Mouse back/forward also switches tabs. Shift+arrows stay with the terminal. Alt+arrows prioritize split panes." }
        );
        card(p)
            .child(block(
                self.t("终端键位", "Newline shortcut"),
                newline_hint,
                newline,
            ))
            .child(div().h(px(1.)).bg(rgb(p.line)))
            .child(block(
                self.t("终端标签切换", "Switch tabs"),
                tabs_hint,
                tabs,
            ))
            .when(custom, |el| {
                let label = self.t(
                    "当前为自定义标签切换键，可在下方分别修改。",
                    "Custom tab shortcuts are active. Edit them below.",
                );
                el.child(text(label, 12., p.accent).pb(px(11.)))
            })
    }

    fn command_row(&self, index: usize, p: Theme, cx: &Context<Self>) -> Div {
        let (id, zh, en) = COMMANDS[index];
        let binding = self.prefs.appearance.binding(id);
        let customized = binding != default_binding(id);
        let recording = self.preferences.recording == Some(index);
        let mut label = col().flex_1().min_w_0().gap(px(3.)).child(
            text(self.t(zh, en), 13.5, p.text)
                .font_weight(FontWeight::MEDIUM)
                .truncate()
                .id(("command-label", index))
                .tooltip(p.tip(self.t(zh, en))),
        );
        if id == "d" && self.prefs.appearance.splits.close_on_unsplit {
            label = label.child(text(
                self.t(
                    "取消分屏将关闭当前窗格内的所有终端",
                    "Unsplitting closes all terminals in the focused pane",
                ),
                12.,
                p.red,
            ));
        }
        if terminal_reserved(binding) {
            label = label.child(text(
                self.t(
                    "终端聚焦时此组合由终端保留",
                    "Reserved when the terminal has focus",
                ),
                12.,
                p.red,
            ));
        } else if previous_default(id) == Some(binding)
            && let Some(&(_, zh, en)) = COMMANDS.iter().find(|&&(other, _, _)| {
                other != id && self.prefs.appearance.binding(other) == default_binding(id)
            })
        {
            label = label.child(text(
                format!(
                    "{} · {}: {}",
                    display(default_binding(id)),
                    self.t("已分配给", "Assigned to"),
                    self.t(zh, en)
                ),
                12.,
                p.muted,
            ));
        }
        let mut item = row().flex_none().py(px(11.)).gap(px(8.)).child(label);
        if recording {
            item = item
                .child(
                    text(self.t("请按下快捷键…", "Press keys…"), 12., p.on_primary)
                        .px(px(10.))
                        .py(px(4.))
                        .bg(rgb(p.primary))
                        .rounded_full(),
                )
                .child(
                    p.button(("unbind", index), self.t("清空", "Clear"))
                        .h(px(28.))
                        .text_size(px(12.))
                        .on_click(
                            cx.listener(move |ui, _, _, cx| ui.bind_shortcuts(&[(id, "")], cx)),
                        ),
                )
                .child(
                    p.button(("cancel-key", index), self.t("取消", "Cancel"))
                        .h(px(28.))
                        .text_size(px(12.))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.preferences.recording = None;
                            cx.notify();
                        })),
                );
        } else {
            let key = if binding.is_empty() {
                self.t("未设置", "Not set").to_owned()
            } else {
                display(binding)
            };
            let record = move |ui: &mut Workspace,
                               _: &gpui::ClickEvent,
                               window: &mut gpui::Window,
                               cx: &mut Context<Self>| {
                window.focus(&ui.focus, cx);
                ui.record_shortcut(index, cx);
            };
            let cap = text(
                key,
                12.,
                if binding.is_empty() {
                    p.muted
                } else if customized {
                    p.accent
                } else {
                    p.text
                },
            )
            .id(("keycap", index))
            .cursor_pointer()
            .min_w(px(104.))
            .px(px(10.))
            .py(px(4.))
            .line_height(px(17.))
            .text_center()
            .rounded_md()
            .font_family(crate::platform::CODE_FONT)
            .font_weight(FontWeight::MEDIUM)
            .bg(rgb(p.bg))
            .border_1()
            .border_b_2()
            .border_color(rgb(p.line))
            .hover(move |s| s.border_color(rgb(p.accent)))
            .on_click(cx.listener(record));
            item = item
                .when(customized, |el| {
                    let original = default_binding(id);
                    let label = if original.is_empty() {
                        self.t("未设置", "Not set").to_owned()
                    } else {
                        display(original)
                    };
                    el.child(
                        p.icon_button(("reset-key", index), REFRESH)
                            .tooltip(p.tip(format!("{} {label}", self.t("恢复", "Restore"))))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.bind_shortcuts(&[(id, original)], cx)
                            })),
                    )
                })
                .child(cap)
                .child(
                    p.button(("edit-key", index), self.t("修改", "Change"))
                        .h(px(28.))
                        .text_size(px(12.))
                        .on_click(cx.listener(record)),
                );
        }
        item
    }

    pub(super) fn shortcuts_page(&self, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.preferences;
        let line = &state.shortcut_search;
        let hint = self.t(
            if MAC {
                "搜索命令或快捷键  Cmd+F"
            } else {
                "搜索命令或快捷键  Ctrl+F"
            },
            if MAC {
                "Search commands or keys  Cmd+F"
            } else {
                "Search commands or keys  Ctrl+F"
            },
        );
        let search = row()
            .id("shortcut-search")
            .flex_1()
            .min_w_0()
            .h(px(32.))
            .cursor_text()
            .when(state.searching_key, |el| {
                el.child(self.line_field(line, hint, p, cx))
            })
            .when(!state.searching_key, |el| {
                el.px(px(10.))
                    .gap(px(8.))
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .rounded_md()
                    .hover(move |s| s.border_color(rgb(p.muted)))
                    .child(icon(SEARCH, 14., p.muted))
                    .child(if line.query.is_empty() {
                        text(hint, 13., p.muted)
                    } else {
                        text(&line.query, 13., p.text).truncate()
                    })
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ui, _, window, cx| {
                    window.focus(&ui.focus, cx);
                    ui.preferences.recording = None;
                    ui.preferences.searching_key = true;
                    ui.preedit.clear();
                    cx.notify();
                }),
            );
        let mut actions = row().gap(px(8.)).child(search);
        if !line.query.is_empty() {
            actions = actions.child(
                p.icon_button("clear-shortcut-search", CROSS)
                    .tooltip(p.tip(self.t("清空搜索", "Clear search")))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.preferences.shortcut_search = Line::default();
                        ui.preferences.recording = None;
                        ui.preferences.searching_key = true;
                        ui.preedit.clear();
                        cx.notify();
                    })),
            );
        }
        let mut list = col()
            .id(("shortcut-list", !line.query.is_empty() as usize))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .px(self.settings_gutter())
            .pt(px(20.))
            .pb(px(44.))
            .gap(px(10.));
        if line.query.trim().is_empty() {
            list = list
                .child(section(self.t("终端与标签行为", "Terminal & tabs"), p))
                .child(self.shortcut_behavior(p, cx));
        }
        let reset = p
            .button("reset-keys", self.t("恢复默认", "Reset default"))
            .h(px(28.))
            .text_size(px(12.))
            .on_click(cx.listener(|ui, _, _, cx| {
                if !ui.provider_writable(cx) {
                    return;
                }
                ui.preferences.recording = None;
                ui.preferences.searching_key = false;
                ui.preedit.clear();
                ui.prefs.appearance.shortcuts = Shortcuts::default();
                ui.prefs.appearance.key_options.bindings.clear();
                ui.prefs.appearance.key_options.copy_ai = None;
                ui.prefs.appearance.key_options.palette = None;
                ui.save_provider_change(
                    ui.t("已恢复默认快捷键", "Default shortcuts restored")
                        .into(),
                    cx,
                );
                cx.notify();
            }));
        let mut editable = 0;
        for clipboard in [true, false] {
            let mut group = card(p);
            let mut count = 0;
            for (index, &(id, zh, en)) in COMMANDS.iter().enumerate() {
                if matches!(id, "c" | "v" | "copy-ai") != clipboard
                    || !matches_query(&line.query, zh, en, &self.shortcut_label(id))
                {
                    continue;
                }
                if count != 0 {
                    group = group.child(div().h(px(1.)).bg(rgb(p.line)));
                }
                count += 1;
                group = group.child(self.command_row(index, p, cx));
            }
            editable += count;
            if count > 0 && clipboard {
                let note = self.t(
                    "仅通过用户操作访问本机剪贴板。终端 OSC 52 读写已关闭。",
                    "Only user actions access the clipboard. OSC 52 read and write are disabled.",
                );
                list = list
                    .child(section(self.t("剪贴板", "Clipboard"), p).mt(px(6.)))
                    .child(group.child(text(note, 12., p.muted).pb(px(11.))));
            } else if count > 0 {
                list = list
                    .child(
                        row()
                            .mt(px(4.))
                            .flex_none()
                            .justify_between()
                            .child(section(self.t("快捷键绑定", "Shortcut bindings"), p))
                            .child(reset),
                    )
                    .child(group);
                break;
            }
        }
        let mut fixed = 0;
        let mut group = card(p);
        for (index, &(chord, zh, en)) in FIXED.iter().enumerate() {
            let chord = if MAC && !matches!(chord, "Ctrl + C" | "Ctrl + F / V" | "Ctrl + Tab") {
                chord.replace("Ctrl", PRIMARY).replace("Alt", OPTION)
            } else {
                chord.to_owned()
            };
            if !matches_query(&line.query, zh, en, &chord) {
                continue;
            }
            if fixed != 0 {
                group = group.child(div().h(px(1.)).bg(rgb(p.line)));
            }
            fixed += 1;
            group = group.child(
                row()
                    .py(px(10.))
                    .gap(px(10.))
                    .flex_none()
                    .child(
                        text(self.t(zh, en), 13., p.sub)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .id(("fixed-label", index))
                            .tooltip(p.tip(self.t(zh, en))),
                    )
                    .child(p.badge(chord)),
            );
        }
        if fixed > 0 {
            list = list
                .child(section(self.t("固定快捷键", "Fixed shortcuts"), p).mt(px(8.)))
                .child(group);
        }
        if fixed + editable == 0 {
            list = list.child(
                text(
                    self.t("未找到匹配的快捷键动作", "No matching shortcuts"),
                    14.,
                    p.muted,
                )
                .py(px(30.))
                .text_center(),
            );
        }
        let intro = self.t(
            "录制、清空和恢复默认快捷键绑定。Esc 取消，冲突时保留原绑定。",
            "Record, clear or reset shortcuts. Esc cancels. Conflicts keep the previous binding.",
        );
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                self.settings_heading(self.t("快捷键", "Keyboard shortcuts"), intro, p, cx)
                    .child(actions),
            )
            .child(list)
    }
}

fn card(p: Theme) -> Div {
    p.settings_card().px(px(16.))
}

fn section(label: &str, p: Theme) -> Div {
    text(label, 13., p.muted)
        .flex_none()
        .font_weight(FontWeight::SEMIBOLD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_defaults_match_displayed_terminal_and_workspace_actions() {
        let settings = Appearance::default();
        assert!(settings.valid());
        for (combo, id) in [
            ("ctrl-w", "w"),
            ("ctrl-b", "b"),
            ("ctrl-f", "f"),
            ("ctrl-k", "sessions"),
            ("ctrl-p", "palette"),
            ("ctrl-shift-p", "p"),
            ("ctrl-home", "top"),
            ("ctrl-end", "bottom"),
            ("pageup", "up"),
            ("pagedown", "down"),
            ("ctrl-shift-c", "c"),
            ("ctrl-shift-v", "v"),
            ("ctrl-shift-t", "t"),
            ("alt-left", "prev"),
            ("alt-right", "next"),
            ("f11", "fullscreen"),
        ] {
            let key = Keystroke::parse(combo).unwrap();
            assert_eq!(settings.shortcut_action(&key, true), Some(id), "{combo}");
            assert_eq!(
                display(settings.binding(id)),
                display(&recorded(&key).unwrap())
            );
        }
    }

    #[test]
    fn upgraded_defaults_never_displace_explicit_shortcuts_or_cleared_actions() {
        let mut settings: Appearance = serde_json::from_str(
            r#"{
            "key_options":{"bindings":{
                "t":"ctrl-w","g":"ctrl-p","h":"ctrl-k","p":"pageup","f":""
            },"copy_ai":"ctrl-b"}
        }"#,
        )
        .unwrap();
        assert!(settings.valid());
        for (id, expected) in [
            ("w", "w"),
            ("b", "b"),
            ("f", ""),
            ("sessions", ""),
            ("palette", ""),
            ("up", "shift-pageup"),
            ("t", "ctrl-w"),
            ("g", "ctrl-p"),
            ("copy-ai", "ctrl-b"),
        ] {
            assert_eq!(settings.binding(id), expected, "{id}");
        }
        let options = &mut settings.key_options;
        assert!(
            options
                .assign(&settings.shortcuts, &[("palette", "ctrl-p")])
                .is_err()
        );
        options
            .assign(&settings.shortcuts, &[("t", ""), ("palette", "ctrl-q")])
            .unwrap();
        let stored = serde_json::to_value(&settings).unwrap();
        assert!(stored["key_options"]["bindings"].get("palette").is_none());
        let loaded: Appearance = serde_json::from_value(stored).unwrap();
        assert!(loaded.valid());
        assert_eq!(loaded.binding("palette"), "ctrl-q");
        assert_eq!(loaded.binding("w"), "w");
        assert_eq!(loaded.binding("f"), "");
        assert_eq!(loaded.binding("t"), "");
    }

    #[test]
    fn interactive_bindings_cannot_displace_defaults_and_survive_downgrade() {
        let mut settings = Appearance::default();
        let options = &mut settings.key_options;
        for key in [
            "ctrl-p",
            "ctrl-w",
            "ctrl-b",
            "ctrl-k",
            "pageup",
            "ctrl-home",
        ] {
            assert!(options.assign(&settings.shortcuts, &[("g", key)]).is_err());
        }
        assert!(options.empty());
        options.assign(&settings.shortcuts, &[("g", "w")]).unwrap();
        assert_eq!(options.bindings["w"], "ctrl-w");
        options.assign(&settings.shortcuts, &[("g", "g")]).unwrap();
        assert!(options.empty());
    }

    #[test]
    fn old_terminal_chord_overrides_are_retained_only_outside_the_terminal() {
        for combo in ["ctrl-c", "ctrl-a", "alt-v"] {
            let mut settings = Appearance::default();
            settings
                .key_options
                .bindings
                .insert("g".into(), combo.into());
            assert!(settings.valid());
            let key = Keystroke::parse(combo).unwrap();
            assert_eq!(settings.shortcut_action(&key, true), None);
            assert_eq!(settings.shortcut_action(&key, false), Some("g"));
        }
    }

    #[test]
    fn ai_path_binding_preserves_older_custom_keys_and_round_trips() {
        let mut settings: Appearance =
            serde_json::from_str(r#"{"key_options":{"bindings":{"t":"alt-p"}}}"#).unwrap();
        let key = Keystroke::parse("alt-p").unwrap();
        assert!(settings.valid());
        assert_eq!(settings.shortcut_action(&key, false), Some("t"));
        assert_eq!(settings.binding("copy-ai"), "");
        assert!(
            settings
                .key_options
                .assign(&settings.shortcuts, &[("copy-ai", "alt-p")])
                .is_err()
        );

        let mut settings = Appearance::default();
        assert_eq!(settings.shortcut_action(&key, false), Some("copy-ai"));
        assert_eq!(settings.shortcut_action(&key, true), None);
        assert!(
            settings
                .key_options
                .assign(&settings.shortcuts, &[("t", "alt-p")])
                .is_err()
        );
        for combo in ["", "alt-m", "alt-p"] {
            settings
                .key_options
                .assign(&settings.shortcuts, &[("copy-ai", combo)])
                .unwrap();
            let stored = serde_json::to_value(&settings).unwrap();
            assert!(stored["key_options"]["bindings"].get("copy-ai").is_none());
            settings = serde_json::from_value(stored).unwrap();
            assert!(settings.valid());
            assert_eq!(settings.binding("copy-ai"), combo);
        }
        assert!(settings.key_options.empty());
    }

    #[test]
    fn ai_path_rejects_reserved_or_invalid_bindings() {
        for combo in [
            "alt-n",
            "alt-shift-n",
            "ctrl-f",
            "ctrl-e",
            "alt-f",
            "f2",
            "end",
            "ctrl-o",
        ] {
            let options = ShortcutOptions {
                copy_ai: Some(combo.to_string()),
                ..Default::default()
            };
            assert!(!options.valid(&Shortcuts::default()), "{combo}");
        }
    }

    #[test]
    fn legacy_v7_and_extended_bindings_share_one_dispatch() {
        let mut settings: Appearance = serde_json::from_str(r#"{"shortcuts":{"t":"k"}}"#).unwrap();
        assert!(settings.valid());
        let press = |name| Keystroke::parse(name).unwrap();
        assert_eq!(
            settings.shortcut_action(&press("ctrl-shift-k"), true),
            Some("t")
        );
        assert_eq!(settings.shortcut_action(&press("ctrl-shift-t"), true), None);
        settings
            .key_options
            .assign(
                &settings.shortcuts,
                &[("t", "ctrl-q"), ("g", ""), ("up", "pageup")],
            )
            .unwrap();
        let loaded: Appearance =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert!(loaded.valid());
        assert_eq!(loaded.shortcut_action(&press("ctrl-shift-k"), true), None);
        assert_eq!(loaded.shortcut_action(&press("ctrl-q"), true), Some("t"));
        assert_eq!(loaded.shortcut_action(&press("pageup"), true), Some("up"));
        assert_eq!(loaded.shortcut_action(&press("ctrl-shift-g"), true), None);
        assert_eq!(display(loaded.binding("t")), format!("{PRIMARY}+Q"));
        assert_eq!(display(loaded.binding("g")), "");
    }

    #[test]
    fn tab_pair_is_atomic_and_terminal_shift_arrows_are_reserved() {
        let mut settings = Appearance::default();
        let previous = Keystroke::parse("alt-left").unwrap();
        let modifiers = Keystroke::parse("shift-left").unwrap();
        assert_eq!(settings.shortcut_action(&previous, true), Some("prev"));
        let pair = [("prev", "shift-left"), ("next", "shift-right")];
        settings
            .key_options
            .assign(&settings.shortcuts, &[("g", "shift-right")])
            .unwrap();
        assert!(
            settings
                .key_options
                .assign(&settings.shortcuts, &pair)
                .is_err()
        );
        assert_eq!(settings.shortcut_action(&previous, false), Some("prev"));
        settings
            .key_options
            .assign(&settings.shortcuts, &[("g", "")])
            .unwrap();
        settings
            .key_options
            .assign(&settings.shortcuts, &pair)
            .unwrap();
        assert_eq!(settings.shortcut_action(&modifiers, false), Some("prev"));
        assert_eq!(settings.shortcut_action(&modifiers, true), None);
        assert_eq!(settings.shortcut_action(&previous, true), None);
    }

    #[test]
    fn cli_newline_is_semantic_and_never_sends_plain_enter_on_mismatch() {
        let settings: Appearance =
            serde_json::from_str(r#"{"key_options":{"newline":"Ctrl"}}"#).unwrap();
        let enter = Keystroke::parse("enter").unwrap();
        let ctrl = Keystroke::parse("ctrl-enter").unwrap();
        let shift = Keystroke::parse("shift-enter").unwrap();
        let kitty = TermMode::DISAMBIGUATE_ESC_CODES;
        assert_eq!(settings.composer_newline(&enter, Tool::Claude, kitty), None);
        assert_eq!(settings.composer_newline(&ctrl, Tool::Cmd, kitty), None);
        assert_eq!(
            settings.composer_newline(&ctrl, Tool::Codex, kitty),
            Some(&b"\x1b\r"[..])
        );
        assert_eq!(
            settings.composer_newline(&ctrl, Tool::Pi, kitty),
            Some(&b"\x1b[13;2u"[..])
        );
        assert_eq!(
            settings.composer_newline(&ctrl, Tool::Claude, TermMode::default()),
            Some(&b"\n"[..])
        );
        assert_eq!(
            settings.composer_newline(&shift, Tool::Claude, kitty),
            Some(&b""[..])
        );
    }

    #[test]
    fn fixed_combinations_and_plain_typing_are_not_accepted() {
        for key in [
            "ctrl-v",
            "ctrl-o",
            "ctrl-tab",
            "ctrl-shift-1",
            "ctrl-alt-q",
            "shift-z",
            "a",
            "alt-f4",
            "enter",
            "space",
            "escape",
        ] {
            assert_eq!(recorded(&Keystroke::parse(key).unwrap()), None, "{key}");
        }
        for raw in [
            r#"{"g":"f"}"#,
            r#"{"g":"tab"}"#,
            r#"{"g":"!"}"#,
            r#"{"other":"j"}"#,
            r#"{"g":"k","b":"k"}"#,
        ] {
            assert!(!serde_json::from_str::<Shortcuts>(raw).unwrap().valid());
        }
        for raw in [
            r#"{"t":"alt-left"}"#,
            r#"{"copy-ai":"alt-m"}"#,
            r#"{"z":"ctrl-z"}"#,
            r#"{"next":"ctrl-tab"}"#,
            r#"{"t":"shift-a"}"#,
        ] {
            let options = ShortcutOptions {
                bindings: serde_json::from_str(raw).unwrap(),
                ..Default::default()
            };
            assert!(!options.valid(&Shortcuts::default()));
        }
    }

    #[test]
    fn search_accepts_both_labels_and_chord_with_optional_spaces() {
        assert!(matches_query("ctrl + left", "上一个", "Previous", "Ctrl+←"));
        assert!(matches_query("Ctrl+ArrowRight", "下一个", "Next", "Ctrl+→"));
        for query in ["ctrl + shift + G", "CHANGES", "变更"] {
            assert!(matches_query(
                query,
                "Git 变更",
                "Git changes",
                "Ctrl+Shift+G"
            ));
        }
        assert!(!matches_query(
            "Shift+K",
            "Git 变更",
            "Git changes",
            "Ctrl+Shift+G"
        ));
    }
}
