use super::{
    integration::{Notice, Stats},
    shortcuts::{ShortcutOptions, Shortcuts},
};
use crate::{
    model::{Panel, Tool},
    style::*,
    workspace::Workspace,
};
use gpui::{Div, prelude::*, px, rgb};
use serde::{Deserialize, Serialize};

#[derive(Default)]
pub struct Preferences {
    pub(crate) terminal_edit: super::terminal::EditState,
    pub(crate) controls: super::controls::Controls,
    pub recording: Option<usize>,
    pub searching_key: bool,
    pub shortcut_search: crate::find::Line,
    pub dropdown: Option<&'static str>,
    pub(super) stats: Stats,
    pub(super) daily: Option<super::status_bar::Daily>,
    pub(super) events: Vec<Notice>,
}

// Settings and launch use the same ordered list of supported Codex status items.
const CODEX_FIELDS: [&str; 9] = [
    "model-with-reasoning",
    "current-dir",
    "git-branch",
    "context-remaining",
    "context-used",
    "total-input-tokens",
    "total-output-tokens",
    "five-hour-limit",
    "weekly-limit",
];
pub(super) const INFO_COUNT: usize = 16;
const LEGACY_INFO: [(usize, bool); 11] = [
    (0, true),
    (1, true),
    (2, true),
    (3, true),
    (9, true),
    (5, true),
    (4, false),
    (6, false),
    (7, false),
    (8, false),
    (10, false),
];

fn default_info() -> Vec<(usize, bool)> {
    [15, 6, 7, 8, 11, 12, 13, 14]
        .into_iter()
        .map(|id| (id, true))
        .chain([0, 1, 2, 3, 9, 5, 4, 10].into_iter().map(|id| (id, false)))
        .collect()
}

fn read_info<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<(usize, bool)>, D::Error> {
    let mut items = Vec::<(usize, bool)>::deserialize(d)?;
    if items == LEGACY_INFO {
        return Ok(default_info());
    }
    if items.len() == LEGACY_INFO.len() {
        // A custom legacy layout keeps all choices. Missing metrics start unchecked.
        items.extend((LEGACY_INFO.len()..INFO_COUNT).map(|id| (id, false)));
    }
    Ok(items)
}
const UI_FONTS: [&str; 3] = ["Segoe UI", "Microsoft YaHei UI", "Arial"];
const MONO: [&str; 3] = ["Consolas", "Cascadia Mono", "Courier New"];

#[derive(Clone, Copy)]
pub(super) enum List {
    Status,
    Rail,
    Info,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub(crate) terminal: super::terminal::TerminalStyle,
    #[serde(default, skip_serializing_if = "ShortcutOptions::empty")]
    pub(super) key_options: ShortcutOptions,
    pub(crate) general: super::general::General,
    pub(super) accent: usize,
    ui: usize,
    mono: usize,
    pub(super) palette: usize,
    pub dense: bool,
    pub counts: bool,
    pub(super) low_memory: bool,
    pub info_enabled: bool,
    pub(super) status_enabled: bool,
    pub(super) hooks: [bool; 3],
    pub(crate) subagent_split: bool,
    status: Vec<(usize, bool)>,
    rail: Vec<(usize, bool)>,
    // Old builds validate the exact length of "info"; let them fall back to their own defaults.
    #[serde(
        rename = "terminal_info",
        alias = "info",
        deserialize_with = "read_info"
    )]
    info: Vec<(usize, bool)>,
    pub shortcuts: Shortcuts,
}
fn order(count: usize, visible: usize) -> Vec<(usize, bool)> {
    (0..count).map(|id| (id, id < visible)).collect()
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            terminal: Default::default(),
            key_options: Default::default(),
            general: Default::default(),
            accent: 0,
            ui: 0,
            mono: 0,
            palette: 0,
            dense: false,
            counts: true,
            low_memory: false,
            info_enabled: true,
            status_enabled: false,
            hooks: [false, false, false],
            subagent_split: true,
            status: order(CODEX_FIELDS.len(), 4),
            rail: vec![(2, true), (0, true), (3, true), (1, true)],
            info: default_info(),
            shortcuts: Default::default(),
        }
    }
}
impl Appearance {
    pub(crate) fn local_hooks_enabled(&self) -> bool {
        self.hooks.iter().any(|&enabled| enabled)
    }

    pub fn valid(&self) -> bool {
        let valid_order = |list: &[(usize, bool)], n: usize| {
            list.len() == n
                && list.iter().any(|entry| entry.1)
                && (0..n).all(|id| list.iter().any(|entry| entry.0 == id))
        };
        self.ui < UI_FONTS.len()
            && self.mono < MONO.len()
            && self.palette < 4
            && self.accent < 4
            && valid_order(&self.status, CODEX_FIELDS.len())
            && valid_order(&self.rail, 4)
            && valid_order(&self.info, INFO_COUNT)
            && self.terminal.valid()
            && self.general.valid()
            && self.shortcuts.valid()
            && self.key_options.valid(&self.shortcuts)
    }
    pub fn scrollback(&self) -> usize {
        if self.low_memory {
            1000
        } else {
            self.terminal.scrollback
        }
    }
    pub fn theme(&self, light: bool) -> Theme {
        let mut p = self.general.theme(light);
        (p.accent, p.primary, p.active) = match (self.accent, light) {
            (1, false) => (0x80b7ff, 0x3866c6, 0x253650),
            (1, true) => (0x2856b7, 0x345fc7, 0xe4efff),
            (2, false) => (0x6ed8ba, 0x21745d, 0x203930),
            (2, true) => (0x08725b, 0x19785f, 0xe0f5ec),
            (3, false) => (0xc6a5ff, 0x8050c0, 0x392950),
            (3, true) => (0x7144ad, 0x7046b5, 0xeee5ff),
            _ => return p,
        };
        p
    }
    pub fn ui_font(&self) -> &str {
        self.general.face.as_deref().unwrap_or(UI_FONTS[self.ui])
    }
    pub fn mono_font(&self) -> &str {
        self.general.mono_face.as_deref().unwrap_or(MONO[self.mono])
    }
    pub fn background(&self, light: bool) -> u32 {
        self.terminal_palette(light).background
    }
    pub(super) fn stats_visible(&self) -> bool {
        self.rail.iter().any(|&(id, on)| id == 0 && on)
    }
    pub(super) fn toggle_stats(&mut self) -> bool {
        if self.stats_visible() && !self.rail.iter().any(|&(id, on)| id != 0 && on) {
            return false;
        }
        if let Some((_, enabled)) = self.rail.iter_mut().find(|v| v.0 == 0) {
            *enabled = !*enabled;
        }
        true
    }
    pub fn status_line(&self, tool: Tool) -> Option<String> {
        if tool != Tool::Codex || !self.status_enabled {
            return None;
        }
        let fields = self
            .status
            .iter()
            .filter(|v| v.1)
            .map(|&(id, _)| format!("'{}'", CODEX_FIELDS[id]))
            .collect::<Vec<_>>()
            .join(",");
        Some(format!("tui.status_line=[{fields}]"))
    }
    pub fn panels(&self) -> impl Iterator<Item = Panel> + '_ {
        self.rail
            .iter()
            .filter(|v| v.1)
            .map(|&(i, _)| [Panel::Stats, Panel::Git, Panel::Files, Panel::Providers][i])
    }
    pub(crate) fn info_items(&self) -> impl Iterator<Item = usize> + '_ {
        self.info.iter().filter(|v| v.1).map(|v| v.0)
    }
}

#[test]
fn terminal_bar_upgrades_the_old_default_without_overwriting_custom_choices() -> anyhow::Result<()>
{
    let read = |info| {
        serde_json::from_value::<Appearance>(serde_json::json!({"info":info,"info_enabled":false}))
    };
    let a = read(LEGACY_INFO)?;
    assert!(a.valid() && !a.info_enabled);
    assert_eq!(
        a.info_items().collect::<Vec<_>>(),
        [15, 6, 7, 8, 11, 12, 13, 14]
    );
    let mut custom = LEGACY_INFO;
    custom.swap(0, 1);
    let b = read(custom)?;
    assert_eq!(b.info_items().collect::<Vec<_>>(), [1, 0, 2, 3, 9, 5]);
    let reloaded: Appearance = serde_json::from_slice(&serde_json::to_vec(&b)?)?;
    assert!(reloaded.valid() && reloaded.info == b.info);
    custom[0] = custom[1];
    assert!(!read(custom)?.valid());
    Ok(())
}

impl Workspace {
    pub(super) fn option_row(&self, label: &str, p: Theme) -> Div {
        row()
            .min_h(px(50.))
            .flex_none()
            .px(px(15.))
            .gap(px(9.))
            .mb(px(6.))
            .bg(rgb(p.panel))
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.line))
            .child(text(label, 13., p.text).min_w_0().flex_1().truncate())
    }
    pub(super) fn switch(
        &self,
        id: &'static str,
        title: &str,
        enabled: bool,
        access: fn(&mut Appearance) -> &mut bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        self.option_row(title, p).child(self.preference_switch(
            id,
            enabled,
            p,
            move |ui, _| {
                let value = access(&mut ui.prefs.appearance);
                *value = !*value;
            },
            cx,
        ))
    }
    pub(super) fn order_rows(
        &self,
        kind: List,
        labels: &[&'static str],
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        fn entries(a: &mut Appearance, k: List) -> &mut Vec<(usize, bool)> {
            match k {
                List::Info => &mut a.info,
                List::Rail => &mut a.rail,
                List::Status => &mut a.status,
            }
        }
        let a = &self.prefs.appearance;
        let items = match kind {
            List::Info => &a.info,
            List::Rail => &a.rail,
            List::Status => &a.status,
        };
        col()
            .flex_none()
            .child(
                row()
                    .mb(px(10.))
                    .justify_between()
                    .child(text(
                        self.t("显示项目与顺序", "Visibility and order"),
                        13.,
                        p.sub,
                    ))
                    .child(
                        p.button("reset-order", self.t("还原默认", "Reset"))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if !ui.provider_writable(cx) {
                                    return;
                                }
                                *entries(&mut ui.prefs.appearance, kind) =
                                    std::mem::take(entries(&mut Appearance::default(), kind));
                                ui.save();
                                cx.notify();
                            })),
                    ),
            )
            .children(items.iter().enumerate().map(|(index, &(id, checked))| {
                let arrow = |up: bool| {
                    let next = if up {
                        index.checked_sub(1)
                    } else {
                        Some(index + 1).filter(|i| *i < items.len())
                    };
                    p.icon_button(
                        (if up { "raise" } else { "lower" }, id),
                        if up { "M6 15l6-6 6 6" } else { DOWN },
                    )
                    .when(next.is_none(), |el| el.opacity(0.25).cursor_default())
                    .when_some(next, |el, n| {
                        el.on_click(cx.listener(move |ui, _, _, cx| {
                            if !ui.provider_writable(cx) {
                                return;
                            }
                            entries(&mut ui.prefs.appearance, kind).swap(index, n);
                            ui.save();
                            cx.notify();
                        }))
                    })
                };
                row()
                    .h(px(40.))
                    .gap(px(10.))
                    .px(px(10.))
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .child(
                        row()
                            .flex_1()
                            .id(("item-visible", id))
                            .gap(px(10.))
                            .cursor_pointer()
                            .child(
                                row()
                                    .size(px(17.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(if checked { p.primary } else { p.muted }))
                                    .when(checked, |el| {
                                        el.bg(rgb(p.primary)).child(icon(CHECK, 14., p.on_primary))
                                    }),
                            )
                            .child(text(
                                labels[id],
                                13.,
                                if checked { p.text } else { p.muted },
                            ))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if !ui.provider_writable(cx) {
                                    return;
                                }
                                let list = entries(&mut ui.prefs.appearance, kind);
                                if checked && list.iter().filter(|item| item.1).count() == 1 {
                                    ui.show(ui.t("请至少保留一项", "Keep at least one item"), cx);
                                    return;
                                }
                                list[index].1 = !checked;
                                ui.save();
                                cx.notify();
                            })),
                    )
                    .child(arrow(true))
                    .child(arrow(false))
            }))
    }
    pub(super) fn sidebar_settings(&self, p: Theme, cx: &Context<Self>) -> Div {
        col()
            .flex_none()
            .child(self.switch(
                "dense",
                self.t("紧凑项目树", "Compact project tree"),
                self.prefs.appearance.dense,
                |a| &mut a.dense,
                p,
                cx,
            ))
            .child(self.switch(
                "counts",
                self.t("目录与运行数量", "Folder and running counts"),
                self.prefs.appearance.counts,
                |a| &mut a.counts,
                p,
                cx,
            ))
            .child(
                self.order_rows(
                    List::Rail,
                    &[
                        self.t("实时统计", "Live stats"),
                        "Git",
                        self.t("文件", "Files"),
                        self.t("供应商", "Providers"),
                    ],
                    p,
                    cx,
                )
                .mt(px(12.)),
            )
    }
}

#[test]
fn validates_layout_and_isolates_status_line() {
    let mut a = Appearance::default();
    assert!(a.valid() && a.status_line(Tool::Codex).is_none());
    a.status_enabled = true;
    a.status.swap(0, 2);
    a.status[1].1 = false;
    assert_eq!(
        a.status_line(Tool::Codex).as_deref(),
        Some("tui.status_line=['git-branch','model-with-reasoning','context-remaining']")
    );
    assert!(a.status_line(Tool::Claude).is_none());
    assert_eq!(
        a.panels().collect::<Vec<_>>(),
        [Panel::Files, Panel::Stats, Panel::Providers, Panel::Git]
    );
    a.rail = order(4, 4);
    a.rail.swap(1, 3);
    let json = serde_json::to_string(&a).unwrap();
    let old: Appearance = serde_json::from_str(&json).unwrap();
    assert_eq!(old.rail, a.rail);
    a.rail[0].0 = 1;
    assert!(!a.valid());
    a.rail = order(4, 0);
    assert!(!a.valid());
}
