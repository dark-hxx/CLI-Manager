//! 历史来源只决定哪些目录可以被读取；不会修改 CLI Home，也不会写入会话正文。
use super::{Sources, adapters::Kind, reader};
use crate::{
    editor::tool_icon,
    find::Line,
    local_fs::local_path,
    model::{Tool, cli_home},
    settings::Section,
    style::{HISTORY, REFRESH, Theme, col, icon, row, text},
    workspace::{Page, Workspace},
};
use gpui::{
    ClipboardItem, Context, Div, FontWeight, Keystroke, MouseButton, MouseDownEvent,
    PathPromptOptions, Pixels, prelude::*, px, rgb, rgba,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};

const ORDER: [Tool; 2] = [Tool::Claude, Tool::Codex];
const COUNT: usize = ORDER.len() + Kind::ALL.len();
fn extra(slot: usize) -> Option<Kind> {
    Kind::ALL.get(slot.checked_sub(ORDER.len())?).copied()
}

impl Kind {
    pub(super) fn icon(self, p: Theme) -> Div {
        let name = match self {
            Self::Gemini => "brand/GeminiCLI/Color",
            Self::Copilot => "brand/Copilot/Color",
            Self::Antigravity => "brand/Antigravity/Color",
            Self::Grok => "brand/Grok/Mono",
            Self::Kimi => "brand/Kimi/Mono",
            Self::Pi | Self::Omp => "Pi",
            Self::OpenCode => "brand/OpenCode/Mono",
            Self::Kiro => "brand/Kiro/Color",
            Self::Cursor => "brand/Cursor/Mono",
            Self::Cline => "brand/Cline/Mono",
        };
        row()
            .size(px(18.))
            .flex_none()
            .justify_center()
            .child(crate::artwork::brand(name, 14., p.text))
    }
}

fn display_path<'a>(tool: Tool, path: &'a Path, home: Option<&Path>) -> &'a Path {
    if let Some(config) = path.parent()
        && (super::native_source(tool, path, home)
            || config
                .parent()
                .is_some_and(|h| super::native_source(tool, path, Some(h))))
    {
        return config;
    }
    path
}

fn enabled(sources: &Sources, slot: usize) -> bool {
    match extra(slot) {
        Some(k) => sources.extra.get(&k).is_some_and(|v| v.enabled),
        None => sources.get(ORDER[slot]).is_some(),
    }
}

#[derive(Default)]
pub(super) struct Draft {
    cards: [Card; COUNT],
    focus: Option<usize>,
}

#[derive(Default)]
struct Card {
    line: Option<Line>,
    pending: Option<Arc<()>>,
    problem: Option<Issue>,
}

impl Card {
    fn begin(&mut self) -> Weak<()> {
        self.problem = None;
        let token = Arc::new(());
        let owner = Arc::downgrade(&token);
        self.pending = Some(token);
        owner
    }

    fn finish(&mut self, token: &Weak<()>) -> bool {
        if token.strong_count() == 0 {
            return false;
        }
        self.pending = None;
        true
    }

    fn fill(&mut self, path: &Path) {
        if let Some(value) = path.to_str() {
            self.line = Some(Line::from_text(value.into()));
            self.problem = None;
        } else {
            self.problem = Some(Issue::Invalid);
        }
    }

    fn insert(&mut self, value: &str) {
        let Some(line) = &mut self.line else { return };
        let retained = line.retained(str::len);
        if value.chars().any(char::is_control) || value.len() > 4096 - retained.min(4096) {
            self.problem = Some(Issue::Input);
        } else {
            line.insert(value, 4096);
            self.problem = None;
        }
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Issue {
    Empty,
    Invalid,
    Input,
    Missing,
    Browse,
}

impl Issue {
    fn label(self, ui: &Workspace) -> &'static str {
        match self {
            Self::Empty => ui.t("请先填写历史读取位置", "Enter a history location first"),
            Self::Invalid => ui.t("请选择可读的本机目录，不支持卷根、链接、网络路径或另一工具的配置目录。","Choose a readable local folder. Drive roots, links, network paths and the other tool’s config folder are not supported."),
            Self::Input => ui.t("仅支持单行路径，最多 4096 字节。","Enter a single path up to 4096 bytes."),
            Self::Missing => ui.t("未检测到默认历史位置，请手动选择。","No default location detected. Choose a folder manually."),
            Self::Browse => ui.t("无法打开目录选择器","Failed to open the folder picker"),
        }
    }
}

fn validate(tool: Tool, raw: &str, home: Option<&Path>) -> Result<PathBuf, Issue> {
    let value = raw.trim().trim_matches('"');
    if value.is_empty() {
        return Err(Issue::Empty);
    }
    let mut path = PathBuf::from(value);
    if !local_path(&path) || path.file_name().is_none() {
        return Err(Issue::Invalid);
    }
    // 原版输入配置根，CLI-Manager 的已保存来源是 sessions/projects。允许两种输入，
    // 但绝不能把整个 CLI 配置根当作递归索引范围。
    let (config, other, leaf) = match tool {
        Tool::Codex => (".codex", ".claude", "sessions"),
        Tool::Claude => (".claude", ".codex", "projects"),
        _ => return Err(Issue::Invalid),
    };
    if path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(other))
    {
        return Err(Issue::Invalid);
    }
    if path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(config))
        || cli_home::config_dir(tool, home).is_some_and(|p| reader::same_directory(&path, &p))
    {
        path.push(leaf);
    }
    if !cli_home::readable(&path) || !reader::directory(&path) {
        return Err(Issue::Invalid);
    }
    Ok(path)
}

fn detect(tool: Tool, home: Option<&Path>) -> Result<PathBuf, Issue> {
    let path = cli_home::history_dir(tool, home).ok_or(Issue::Missing)?;
    validate(tool, path.to_str().ok_or(Issue::Missing)?, home).map_err(|_| Issue::Missing)
}

impl Sources {
    // 打开工作区或历史页时，自动采用尚未由用户决定的本机默认历史目录。
    // 仅探测标准位置，不采用手选 CLI Home；用户保存、停用或清除后不再覆盖。
    pub(crate) fn adopt_defaults(&mut self) -> bool {
        self.adopt_defaults_with(None, dirs::data_dir().as_deref())
    }

    fn adopt_defaults_with(&mut self, home: Option<&Path>, app: Option<&Path>) -> bool {
        let mut changed = false;
        for tool in ORDER {
            if !self.can_adopt(tool) {
                continue;
            }
            let Ok(path) = detect(tool, home) else {
                continue;
            };
            changed |= self.adopt(tool, path);
        }
        let extra_home = home.map(Path::to_owned).or_else(dirs::home_dir);
        if let Some(base) = extra_home.as_deref() {
            for kind in Kind::ALL {
                if !self.can_adopt_extra(kind) {
                    continue;
                }
                let Some(path) = kind.detect_in(base, app) else {
                    continue;
                };
                // `~/.gemini` 同时被 Antigravity 复用，自动启用 Gemini CLI 时确认存在其 `tmp` 会话目录。
                if kind == Kind::Gemini
                    && !crate::local_fs::local_drive_metadata(&path.join("tmp"))
                        .is_some_and(|m| m.is_dir())
                {
                    continue;
                }
                changed |= self.adopt_extra(kind, path);
            }
        }
        changed
    }
}

fn saved(sources: &Sources, slot: usize) -> &str {
    if let Some(kind) = extra(slot) {
        return sources
            .extra
            .get(&kind)
            .and_then(|v| v.path.to_str())
            .unwrap_or_default();
    }
    let tool = ORDER[slot];
    sources
        .configured(tool)
        .map(|path| display_path(tool, path, sources.home(tool)))
        .and_then(Path::to_str)
        .unwrap_or_default()
}

impl Workspace {
    pub(super) fn in_history_sources(&self) -> bool {
        self.page == Page::Settings && self.section == Section::Sessions
    }

    fn focus_source(&mut self, slot: usize) {
        self.sessions.naming.blur();
        self.sessions.recovery.close();
        let card = &mut self.sessions.sources.cards[slot];
        if card.pending.is_some() {
            return;
        }
        self.preedit.clear();
        card.line.get_or_insert_with(|| {
            Line::from_text(saved(&self.prefs.session_sources, slot).into())
        });
        self.sessions.sources.focus = Some(slot);
    }

    pub(super) fn blur_source(&mut self) {
        self.preedit.clear();
        self.cursor = None;
        self.sessions.sources.focus = None;
    }

    pub(crate) fn history_source_insert(&mut self, text: &str) -> bool {
        if !self.in_history_sources() {
            return false;
        }
        if self.naming_insert(text) {
            return true;
        }
        let Some(slot) = self.sessions.sources.focus else {
            return self.sessions.recovery.insert(text);
        };
        self.sessions.sources.cards[slot].insert(text);
        true
    }

    pub(crate) fn history_source_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.in_history_sources() || self.picking {
            return false;
        }
        if self.naming_key(key, cx) {
            return true;
        }
        let Some(slot) = self.sessions.sources.focus else {
            if self.recovery_key(key, cx) {
                return true;
            }
            if key.key == "tab" {
                self.focus_source(if key.modifiers.shift { COUNT - 1 } else { 0 });
                cx.notify();
                return true;
            }
            return false;
        };
        let card = &mut self.sessions.sources.cards[slot];
        let Some(line) = &mut card.line else {
            return false;
        };
        let ctrl = key.modifiers.control;
        match key.key.as_str() {
            "a" if ctrl => line.select_all(),
            "c" | "x" if ctrl && line.selected() => {
                cx.write_to_clipboard(ClipboardItem::new_string(line.selected_text().to_owned()));
                if key.key == "x" {
                    line.edit("delete");
                    card.problem = None;
                }
            }
            "v" if ctrl => self.paste(cx),
            "escape" => {
                *card = Card::default();
                self.blur_source();
            }
            "tab" => {
                self.blur_source();
                self.focus_source((slot + if key.modifiers.shift { COUNT - 1 } else { 1 }) % COUNT);
            }
            "enter" => self.check_source(slot, false, cx),
            name @ ("backspace" | "delete" | "left" | "right" | "home" | "end") => {
                line.edit(name);
                if matches!(name, "backspace" | "delete") {
                    card.problem = None
                }
            }
            _ => return ctrl || key.modifiers.alt,
        }
        cx.notify();
        true
    }

    fn browse_source(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.picking || self.sessions.sources.cards[slot].pending.is_some() {
            return;
        }
        self.blur_source();
        self.picking = true;
        let token = self.sessions.sources.cards[slot].begin();
        let database = extra(slot).is_some_and(Kind::database);
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: database,
            directories: !database,
            multiple: false,
            prompt: Some(self.t("选择历史读取位置", "Choose history location").into()),
        });
        cx.spawn(async move |this, cx| {
            let result = selected.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                if !ui.in_history_sources() {
                    return;
                }
                let card = &mut ui.sessions.sources.cards[slot];
                if !card.finish(&token) {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.first() {
                            card.fill(path);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => card.problem = Some(Issue::Browse),
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn check_source(&mut self, slot: usize, detect_only: bool, cx: &mut Context<Self>) {
        if self.picking
            || self.history_writing()
            || self.sessions.sources.cards[slot].pending.is_some()
            || (!detect_only && self.sessions.sources.cards[slot].problem == Some(Issue::Input))
        {
            return;
        }
        self.blur_source();
        let tool = ORDER.get(slot).copied();
        let sources = &self.prefs.session_sources;
        let home = tool.and_then(|t| sources.home(t)).map(Path::to_owned);
        let card = &mut self.sessions.sources.cards[slot];
        let raw = card.line.as_ref().map_or_else(
            || saved(sources, slot).to_owned(),
            |line| line.query.clone(),
        );
        let token = card.begin();
        let task = cx.background_spawn(async move {
            let Some(tool) = tool else {
                let kind = extra(slot).ok_or(Issue::Invalid)?;
                let path = if detect_only {
                    kind.detect().ok_or(Issue::Missing)?
                } else {
                    PathBuf::from(raw.trim().trim_matches('"'))
                };
                return (local_path(&path) && kind.valid(&path))
                    .then_some(path)
                    .ok_or(Issue::Invalid);
            };
            if detect_only {
                detect(tool, home.as_deref())
                    .map(|p| display_path(tool, &p, home.as_deref()).to_owned())
            } else {
                validate(tool, &raw, home.as_deref())
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                if !ui.in_history_sources() {
                    return;
                }
                let card = &mut ui.sessions.sources.cards[slot];
                if !card.finish(&token) {
                    return;
                }
                match result {
                    Err(err) => card.problem = Some(err),
                    Ok(path) if detect_only => {
                        card.fill(&path);
                        ui.show(
                            ui.t(
                                "已填入候选位置，请确认后保存。",
                                "Candidate filled in. Confirm and save.",
                            ),
                            cx,
                        );
                    }
                    Ok(path) => ui.apply_source(slot, Some(path), cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_source(&mut self, slot: usize, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.history_writing() || !self.provider_writable(cx) {
            return;
        }
        self.blur_source();
        let msg = if path.is_some() {
            self.t("历史读取位置已保存", "History location saved")
        } else {
            self.t(
                "已清除来源设置，未删除历史文件",
                "Source cleared. History files were not deleted.",
            )
        };
        let sources = &mut self.prefs.session_sources;
        if let Some(kind) = extra(slot) {
            sources.set_extra(kind, path);
        } else {
            let tool = ORDER[slot];
            if sources.get(tool) != path.as_deref() {
                self.agents.forget_source(tool);
            }
            sources.set(tool, path);
        }
        self.sessions.invalidate_index();
        self.sessions.sources.cards[slot] = Card::default();
        self.save_provider_change(msg.into(), cx);
        if slot < ORDER.len() {
            self.refresh_primary_hooks(cx);
        }
        if super::ARCHIVE_AVAILABLE {
            self.refresh_history_backups(cx);
        }
    }

    fn toggle_source(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.history_writing()
            || self.sessions.sources.cards[slot].pending.is_some()
            || !self.provider_writable(cx)
        {
            return;
        }
        if !enabled(&self.prefs.session_sources, slot) {
            // 已确认过的位置重新启用时不能顺带采用尚未保存的检测结果或输入。
            if !saved(&self.prefs.session_sources, slot).is_empty() {
                self.sessions.sources.cards[slot] = Card::default();
            }
            self.check_source(slot, false, cx);
            return;
        }
        self.blur_source();
        if let Some(kind) = extra(slot) {
            self.prefs.session_sources.disable_extra(kind);
        } else {
            self.agents.forget_source(ORDER[slot]);
            self.prefs.session_sources.disable(ORDER[slot]);
        }
        self.sessions.invalidate_index();
        self.save_provider_change(
            self.t(
                "已停用此历史来源，位置已保留",
                "Source disabled. Location retained.",
            )
            .into(),
            cx,
        );
        if slot < ORDER.len() {
            self.refresh_primary_hooks(cx);
        }
        if super::ARCHIVE_AVAILABLE {
            self.refresh_history_backups(cx);
        }
    }

    fn source_field(&self, slot: usize, p: Theme, cx: &Context<Self>) -> Div {
        let draft = &self.sessions.sources;
        let card = &draft.cards[slot];
        let hint = if extra(slot).is_some_and(Kind::database) {
            self.t("选择数据库文件", "Choose database")
        } else {
            self.t("选择目录", "Choose folder")
        };
        let value = card.line.as_ref().map_or_else(
            || saved(&self.prefs.session_sources, slot),
            |l| l.query.as_str(),
        );
        let mut field = row().min_w_0().flex_1().h(px(30.));
        if let Some(line) = &card.line
            && draft.focus == Some(slot)
        {
            field = field
                .child(
                    self.line_field(line, hint, p, cx)
                        .bg(rgb(p.bg))
                        .font_family(crate::platform::CODE_FONT),
                )
                .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                    if ui.sessions.sources.focus == Some(slot) {
                        ui.blur_source();
                        cx.notify();
                    }
                }));
        } else {
            field = field.child(
                row()
                    .id(("source-location", slot))
                    .flex_1()
                    .min_w_0()
                    .h(px(30.))
                    .px(px(9.))
                    .rounded_md()
                    .bg(rgb(p.bg))
                    .border_1()
                    .border_color(rgb(if card.problem.is_some() {
                        p.red
                    } else {
                        p.line
                    }))
                    .hover(move |s| s.border_color(rgb(p.muted)))
                    .cursor_text()
                    .child(
                        if value.is_empty() {
                            text(hint, 12., p.muted)
                        } else {
                            text(value, 12., p.text).font_family(crate::platform::CODE_FONT)
                        }
                        .truncate(),
                    )
                    .when(!value.is_empty(), |el| {
                        el.tooltip(p.tip(String::from(value)))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ui, e: &MouseDownEvent, w, cx| {
                            w.focus(&ui.focus, cx);
                            ui.focus_source(slot);
                            if let Some(line) = &mut ui.sessions.sources.cards[slot].line {
                                line.press(e.position);
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
        field.child(
            p.button(("source-browse", slot), self.t("浏览", "Browse"))
                .h(px(29.))
                .px(px(8.))
                .ml(px(5.))
                .text_size(px(12.))
                .on_click(cx.listener(move |ui, _, _, cx| ui.browse_source(slot, cx))),
        )
    }

    fn history_source_card(&self, slot: usize, p: Theme, cx: &Context<Self>) -> Div {
        let kind = extra(slot);
        let (label, id, leaf) = if let Some(k) = kind {
            (
                k.label(),
                k.id(),
                if k.database() {
                    self.t("数据库文件", "Database")
                } else if k.config_root() {
                    self.t("配置目录", "Config folder")
                } else {
                    self.t("会话目录", "Sessions")
                },
            )
        } else if ORDER[slot] == Tool::Claude {
            ("Claude Code", "claude", ".claude")
        } else {
            ("Codex CLI", "codex", ".codex")
        };
        let sources = &self.prefs.session_sources;
        let card = &self.sessions.sources.cards[slot];
        let active = enabled(sources, slot);
        let busy = card.pending.is_some();
        let original = saved(sources, slot);
        let dirty = card.line.as_ref().is_some_and(|l| l.query != original);
        let (status, tint) = if busy {
            (self.t("正在检查…", "Checking…"), p.muted)
        } else if let Some(problem) = card.problem {
            (problem.label(self), p.red)
        } else if dirty {
            (
                self.t(
                    "位置尚未保存，确认后请点保存。",
                    "Unsaved location. Confirm and save.",
                ),
                p.accent,
            )
        } else if active {
            (
                self.t("已确认一个读取位置", "One location confirmed"),
                p.sub,
            )
        } else if !original.is_empty() {
            (
                self.t("已停用，保留上次读取位置", "Disabled · Location retained"),
                p.sub,
            )
        } else {
            (
                self.t(
                    "检测只填入候选位置，需手动保存。",
                    "Detection only suggests a folder. Save to enable.",
                ),
                p.muted,
            )
        };
        let button = |name: &'static str, label: &'static str| {
            p.button((name, slot), label)
                .h(px(27.))
                .text_size(px(12.))
                .px(px(9.))
        };
        let action = row()
            .gap(px(6.))
            .flex_none()
            .child(
                button("detect-history", "")
                    .child(icon(REFRESH, 13., p.sub))
                    .child(self.t("检测", "Detect"))
                    .tooltip(p.tip(self.t(
                        "查找此 CLI 的默认历史位置",
                        "Find the default history location for this CLI",
                    )))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.check_source(slot, true, cx))),
            )
            .child(
                button("save-history", self.t("保存", "Save"))
                    .tooltip(p.tip(self.t(
                        "检查并启用这个位置  Enter",
                        "Validate and enable this location  Enter",
                    )))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.check_source(slot, false, cx))),
            )
            .child(
                button("clear-history", self.t("清除", "Clear"))
                    .text_color(rgb(p.red))
                    .bg(rgb(p.rail))
                    .border_color(rgb(p.rail))
                    .tooltip(p.tip(self.t(
                        "只移除读取位置，不删除文件",
                        "Remove the location without deleting files",
                    )))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.apply_source(slot, None, cx))),
            );
        let switch = self
            .switch_view(("history-enabled", slot), active, p)
            .tooltip(p.tip(if active {
                self.t("停用读取并保留位置", "Disable reading and retain location")
            } else {
                self.t("启用历史会话来源", "Enable history source")
            }))
            .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_source(slot, cx)));
        col()
            .flex_1()
            .flex_basis(px(326.))
            .min_w_0()
            .max_w_full()
            .p(px(14.))
            .gap(px(10.))
            .rounded(px(10.))
            .border_1()
            .bg(rgb(p.rail))
            .border_color(rgba(p.line << 8 | 0x99))
            .hover(move |s| s.border_color(rgb(p.line)))
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        row()
                            .size(px(32.))
                            .justify_center()
                            .rounded_lg()
                            .bg(rgb(p.hover))
                            .child(kind.map_or_else(|| tool_icon(ORDER[slot], p), |k| k.icon(p))),
                    )
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(text(label, 14., p.text).font_weight(FontWeight::SEMIBOLD))
                            .child(text(id, 12., p.muted).font_family(crate::platform::CODE_FONT)),
                    )
                    .child(switch),
            )
            .child(
                col()
                    .gap(px(5.))
                    .child(text(
                        if kind.is_some() {
                            leaf.to_owned()
                        } else {
                            format!("{} · {leaf}", self.t("配置目录", "Config folder"))
                        },
                        12.,
                        p.sub,
                    ))
                    .child(self.source_field(slot, p, cx)),
            )
            .child(
                row()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(
                        p.badge("list: supported")
                            .text_size(px(10.))
                            .text_color(rgb(p.green))
                            .bg(rgba(p.green << 8 | 0x19)),
                    )
                    .child(p.badge("from: unsupported").text_size(px(10.)))
                    .child(p.badge("to: unsupported").text_size(px(10.))),
            )
            .child(
                row()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        text(status, 11., tint)
                            .flex_1()
                            .min_w(px(96.))
                            .line_height(px(16.)),
                    )
                    .child(action.when(busy, |el| el.opacity(0.6))),
            )
    }

    pub fn sessions_page(&self, p: Theme, _height: Pixels, cx: &Context<Self>) -> Div {
        let heading = self.settings_heading(
            self.t("历史会话", "Session history"),
            self.t(
                "管理各 CLI 的历史会话目录与索引来源。",
                "Manage CLI session folders and indexing sources.",
            ),
            p,
            cx,
        );
        let active = (0..COUNT)
            .filter(|&slot| enabled(&self.prefs.session_sources, slot))
            .count();
        let count = format!("{} {active}", self.t("已启用", "Enabled"));
        let title = row()
            .gap(px(8.))
            .flex_wrap()
            .child(
                text(self.t("历史会话来源", "History sources"), 15., p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                p.badge(count)
                    .bg(rgba(p.primary << 8 | 0x20))
                    .text_color(rgb(p.accent)),
            )
            .child(gpui::div().flex_1())
            .child(
                p.button("open-history-workspace", "")
                    .h(px(30.))
                    .child(icon(HISTORY, 15., p.sub))
                    .child(self.t("打开会话历史", "Open session history"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_sessions(None, cx))),
            );
        let hint = self.t(
            "Claude Code 和 Codex 的配置目录与 Hook 同步，不改变启动 Home；各 CLI 已存在的本机默认历史目录会自动启用，停用或清除后不再自动恢复。其他来源保持只读。",
            "Claude Code and Codex share config folders with Hooks without changing launch Home. Existing default local history folders are enabled automatically; disabled or cleared sources stay off. Other sources remain read-only.",
        );
        let body = col()
            .id("history-settings")
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .px(self.settings_gutter())
            .py(px(20.))
            .gap(px(14.))
            .child(self.naming_panel(p, cx))
            .when(super::ARCHIVE_AVAILABLE, |body| {
                body.child(self.history_backup_panel(p, cx))
            })
            .when(!super::ARCHIVE_AVAILABLE, |body| {
                let note = self.t(
                    "此平台暂不支持删除或还原历史文件。清除来源只会停止索引，不会删除文件。",
                    "Deleting and restoring history files is not supported on this platform yet. Clearing a source stops indexing without deleting files.",
                );
                body.child(text(note, 12., p.sub).line_height(px(18.)))
            })
            .child(
                col()
                    .gap(px(6.))
                    .flex_none()
                    .child(title)
                    .child(text(hint, 12., p.sub).line_height(px(18.))),
            )
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .items_stretch()
                    .gap(px(12.))
                    .flex_none()
                    .children((0..COUNT).map(|slot| self.history_source_card(slot, p, cx))),
            )
            .when(cfg!(windows), |body| {
                body.child(self.wsl_sources_panel(p, cx))
            });
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(heading)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Settings;
    use std::fs;

    #[test]
    fn adopts_default_sources_once_without_overriding_explicit_choices() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("home");
        let codex = home.join(".codex/sessions");
        let claude = home.join(".claude/projects");
        let agy = home.join(".gemini/antigravity-cli");
        let pi = home.join(".pi/agent/sessions");
        let mut sources = Sources::default();

        assert!(!sources.adopt_defaults_with(Some(&home), None));
        assert!(sources.empty());

        fs::create_dir_all(&codex)?;
        assert!(sources.adopt_defaults_with(Some(&home), None));
        assert_eq!(sources.get(Tool::Codex), Some(codex.as_path()));
        assert_eq!(sources.get(Tool::Claude), None);

        fs::create_dir_all(&claude)?;
        fs::create_dir_all(&agy)?;
        fs::create_dir_all(&pi)?;
        assert!(sources.adopt_defaults_with(Some(&home), None));
        assert_eq!(sources.get(Tool::Claude), Some(claude.as_path()));
        assert_eq!(
            sources
                .extra
                .get(&Kind::Antigravity)
                .map(|v| (v.path.as_path(), v.enabled)),
            Some((agy.as_path(), true))
        );
        assert_eq!(
            sources
                .extra
                .get(&Kind::Pi)
                .map(|v| (v.path.as_path(), v.enabled)),
            Some((pi.as_path(), true))
        );
        assert!(!sources.adopt_defaults_with(Some(&home), None));

        sources.disable(Tool::Codex);
        sources.disable_extra(Kind::Antigravity);
        assert_eq!(sources.get(Tool::Codex), None);
        assert_eq!(sources.configured(Tool::Codex), Some(codex.as_path()));
        let mut restarted: Sources = serde_json::from_slice(&serde_json::to_vec(&sources)?)?;
        assert!(!restarted.adopt_defaults_with(Some(&home), None));
        assert_eq!(restarted.get(Tool::Codex), None);
        assert_eq!(restarted.configured(Tool::Codex), Some(codex.as_path()));
        assert_eq!(restarted.get(Tool::Claude), Some(claude.as_path()));
        assert_eq!(
            restarted
                .extra
                .get(&Kind::Antigravity)
                .map(|v| (v.path.as_path(), v.enabled)),
            Some((agy.as_path(), false))
        );

        restarted.set(Tool::Claude, None);
        restarted.set_extra(Kind::Antigravity, None);
        restarted.set_extra(Kind::Pi, None);
        let mut restarted: Sources = serde_json::from_slice(&serde_json::to_vec(&restarted)?)?;
        assert!(!restarted.adopt_defaults_with(Some(&home), None));
        assert!(restarted.empty());
        assert_eq!(restarted.configured(Tool::Claude), None);
        assert!(!restarted.extra.contains_key(&Kind::Antigravity));
        assert!(!restarted.extra.contains_key(&Kind::Pi));

        let custom = home.join("custom-codex");
        fs::create_dir_all(&custom)?;
        let mut manual = Sources::default();
        manual.set(Tool::Codex, Some(custom.clone()));
        assert!(manual.adopt_defaults_with(Some(&home), None));
        assert_eq!(manual.get(Tool::Codex), Some(custom.as_path()));
        assert_eq!(manual.get(Tool::Claude), Some(claude.as_path()));
        assert_eq!(
            manual
                .extra
                .get(&Kind::Antigravity)
                .map(|v| (v.path.as_path(), v.enabled)),
            Some((agy.as_path(), true))
        );
        Ok(())
    }

    #[test]
    fn detection_only_fills_a_draft_and_config_roots_map_to_history() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("测试 Home");
        for (tool, root, leaf) in [
            (Tool::Claude, ".claude", "projects"),
            (Tool::Codex, ".codex", "sessions"),
        ] {
            let config = home.join(root);
            let path = config.join(leaf);
            let mut sources = Sources::default();
            sources.set_home(tool, Some(home.clone()));
            assert_eq!(detect(tool, sources.home(tool)), Err(Issue::Missing));
            fs::create_dir_all(&path)?;
            let candidate = detect(tool, sources.home(tool)).unwrap();
            assert_eq!(candidate, path);
            let mut card = Card::default();
            card.fill(&candidate);
            assert_eq!(card.line.as_ref().unwrap().query, path.to_string_lossy());
            assert!(sources.empty());
            assert_eq!(
                validate(tool, config.to_str().unwrap(), sources.home(tool)),
                Ok(path.clone())
            );
            assert_eq!(
                validate(
                    tool,
                    &format!(" \"{}\" ", path.display()),
                    sources.home(tool)
                ),
                Ok(path)
            );
        }
        Ok(())
    }

    #[test]
    fn hook_follows_confirmed_source_but_not_launch_home() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let home = dir.path().join("custom");
        let mut s = Sources::default();
        for (slot, tool) in ORDER.into_iter().enumerate() {
            let path = cli_home::history_dir(tool, Some(&home)).unwrap();
            fs::create_dir_all(&path)?;
            s.set(tool, Some(path.clone()));
            assert_eq!(s.hook_home(tool), Some(home.as_path()));
            assert_eq!(s.home(tool), None);
            assert_eq!(saved(&s, slot), path.parent().unwrap().to_str().unwrap());
            s.disable(tool);
            assert_eq!(s.hook_home(tool), None);
            s.set(tool, Some(home.join("copy")));
            assert_eq!(s.hook_home(tool), None);
        }
        for slot in ORDER.len()..COUNT {
            let kind = extra(slot).unwrap();
            s.extra.insert(
                kind,
                reader::Extra {
                    path: home.clone(),
                    enabled: true,
                },
            );
            let restored: Sources = serde_json::from_slice(&serde_json::to_vec(&s)?)?;
            assert!(enabled(&restored, slot));
            assert_eq!(saved(&restored, slot), home.to_str().unwrap());
        }
        Ok(())
    }

    #[test]
    fn disabled_paths_survive_restart_without_being_consumed() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let config = temp.path().join("workspace.json");
        let path = temp.path().join("历史");
        fs::create_dir(&path)?;
        let original = path.join("history.jsonl");
        fs::write(&original, b"untouched")?;
        let mut prefs = Settings::default();
        prefs.session_sources =
            serde_json::from_value(serde_json::json!({"codex":path,"claude":null}))?;
        let sources = &mut prefs.session_sources;
        sources.set_home(Tool::Codex, Some(temp.path().to_owned()));
        assert_eq!(sources.get(Tool::Codex), Some(path.as_path()));
        sources.disable(Tool::Codex);
        sources.disable(Tool::Codex);
        assert!(sources.empty());
        assert!(serde_json::to_value(&*sources)?["codex"].is_null());
        prefs.save(&config)?;
        let mut loaded = Settings::load(&config)?.session_sources;
        assert_eq!(loaded.get(Tool::Codex), None);
        assert_eq!(loaded.configured(Tool::Codex), Some(path.as_path()));
        loaded.set(Tool::Codex, Some(path.clone()));
        assert_eq!(loaded.get(Tool::Codex), Some(path.as_path()));
        assert!(loaded.valid());
        loaded.disable(Tool::Codex);
        loaded.set(Tool::Codex, None);
        assert_eq!(loaded.configured(Tool::Codex), None);
        assert_eq!(loaded.home(Tool::Codex), Some(temp.path()));
        assert_eq!(fs::read(original)?, b"untouched");
        Ok(())
    }

    #[test]
    fn paths_and_input_reject_malformed_locations_without_truncation() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("file");
        fs::write(&file, b"not a folder")?;
        let other = temp.path().join(".claude");
        fs::create_dir(&other)?;
        for value in [
            "../sessions",
            file.to_str().unwrap(),
            other.to_str().unwrap(),
        ] {
            assert_eq!(
                validate(Tool::Codex, value, Some(temp.path())),
                Err(Issue::Invalid)
            );
        }
        let mut draft = Card::default();
        draft.fill(temp.path());
        for value in ["bad\npath", &"界".repeat(2000)] {
            draft.insert(value);
            assert_eq!(draft.problem, Some(Issue::Input));
            assert_eq!(
                draft.line.as_ref().unwrap().query,
                temp.path().to_string_lossy()
            );
        }
        let first = draft.begin();
        let second = draft.begin();
        assert!(!draft.finish(&first));
        assert!(draft.finish(&second));
        assert!(!draft.finish(&second));
        Ok(())
    }
}
