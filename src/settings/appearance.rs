use super::{
    conversation::Conversation,
    integration::Notice,
    shortcuts::{ShortcutOptions, Shortcuts},
    statusline::CODEX_FIELDS,
};
use crate::platform::resources::{Machine, Stats, TopProcess};
use crate::{
    model::{Panel, Tool},
    platform::{MONO_FONTS as MONO, UI_FONTS},
    style::*,
    workspace::Workspace,
};
use gpui::{Div, prelude::*, px, rgb};
use serde::{Deserialize, Serialize};

#[derive(Default)]
pub struct Preferences {
    pub(super) gutter: f32,
    pub(super) navigation: gpui::ScrollHandle,
    pub(super) active_section: Option<super::Section>,
    pub(super) general_scroll: gpui::ScrollHandle,
    pub(super) theme_scroll: gpui::ScrollHandle,
    pub(super) terminal_scroll: gpui::ScrollHandle,
    pub(crate) terminal_edit: super::terminal::EditState,
    pub(crate) controls: super::controls::Controls,
    pub recording: Option<usize>,
    pub(crate) external_listener: Option<gpui::Task<()>>,
    pub(crate) hook_toasts: super::integration::HookToasts,
    pub(crate) hook_window: Option<gpui::AnyWindowHandle>,
    pub(crate) project_filter: crate::tree::ProjectFilter,
    pub(crate) local_collapsed: bool,
    pub(crate) sidebar_mode: crate::tree::SidebarMode,
    pub(crate) session_scroll: gpui::ScrollHandle,
    pub(crate) stats_beside_git: bool,
    pub(crate) status_search: crate::find::Line,
    pub(crate) searching_status: bool,
    pub(super) status_theme: Option<usize>,
    pub(super) status_width: Option<u16>,
    pub(super) extra_info: bool,
    pub(super) editing_agy: bool,
    pub(crate) native: super::native::Controls,
    pub(super) editing_codex: bool,
    pub(super) status_row: usize,
    pub(super) status_selected: Option<usize>,
    pub(super) info_scroll: gpui::ScrollHandle,
    pub(super) sidebar_scroll: gpui::ScrollHandle,
    pub(super) about: super::about::AboutState,
    pub searching_key: bool,
    pub shortcut_search: crate::find::Line,
    pub dropdown: Option<&'static str>,
    pub(super) stats: Stats,
    pub(super) samples: std::collections::VecDeque<Stats>,
    pub(super) threads_expanded: bool,
    pub(super) machine: Option<Machine>,
    pub(super) sampled_at: Option<(std::time::Instant, String)>,
    pub(super) stats_refresh: Option<async_channel::Sender<()>>,
    pub(crate) app_memory: super::app_memory::AppMemory,
    pub(super) top_processes: Vec<TopProcess>,
    pub(crate) side_view: super::SideView,
    #[cfg(windows)]
    pub(super) copying_stats: bool,
    pub(super) composition: super::CompositionFocus,
    pub(super) daily: Option<super::status_bar::Daily>,
    pub(super) daily_refresh: Option<async_channel::Sender<()>>,
    pub(super) daily_wanted: bool,
    pub(super) remote_usage: super::remote_usage::RemoteUsage,
    pub(super) remote_stats: super::remote_stats::RemoteStats,
    pub(super) quota: super::quota_bar::QuotaBar,
    pub(super) events: Vec<Notice>,
    pub(crate) chat_stats_override: Option<bool>,
    pub(crate) chat_width_drag: Option<crate::conversation::WidthDrag>,
    /// 对话模式设置页滚动句柄。
    pub(super) conv_scroll: gpui::ScrollHandle,
    /// 对话模式设置页顶部实时预览是否收起。
    pub(super) conv_preview_collapsed: bool,
    /// 对话模式设置页当前打开选择面板的底部槽位索引（0..5）。
    pub(super) conv_footer_slot: Option<usize>,
}

pub(super) const INFO_COUNT: usize = 25;
pub(super) const INFO_ORDER: [usize; INFO_COUNT] = [
    15, 16, 17, 18, 24, 19, 20, 21, 6, 7, 8, 22, 23, 11, 12, 13, 14, 0, 1, 2, 3, 9, 5, 4, 10,
];
const OLD_DEFAULT: [usize; 16] = [15, 6, 7, 8, 11, 12, 13, 14, 0, 1, 2, 3, 9, 5, 4, 10];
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

pub(super) fn default_info() -> Vec<(usize, bool)> {
    INFO_ORDER
        .into_iter()
        .map(|id| (id, OLD_DEFAULT[..8].contains(&id)))
        .collect()
}

fn read_info<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<(usize, bool)>, D::Error> {
    let mut items = Vec::<(usize, bool)>::deserialize(d)?;
    if items == LEGACY_INFO || items == OLD_DEFAULT.map(|id| (id, OLD_DEFAULT[..8].contains(&id))) {
        return Ok(default_info());
    }
    if matches!(items.len(), 11 | 16) {
        let n = items.len();
        if items.iter().any(|(id, _)| *id >= n) {
            return Err(serde::de::Error::custom("invalid legacy info item"));
        }
        items.extend((n..INFO_COUNT).map(|id| (id, false)));
    } else if matches!(items.len(), 24 | 26 | 27) {
        // 额度曾按 CLI 分成几项，现合并为一项：任一启用则保持启用，并留在原位。
        // 从未有过额度的配置默认关闭，排在 Codex Token 之后。
        let on = items.iter().position(|e| e.0 >= 24 && e.1);
        let at = on
            .or_else(|| items.iter().position(|e| e.0 >= 24))
            .or_else(|| items.iter().position(|e| e.0 == 18).map(|i| i + 1))
            .unwrap_or(items.len());
        let at = items[..at].iter().filter(|e| e.0 < 24).count();
        items.retain(|e| e.0 < 24);
        items.insert(at, (24, on.is_some()));
    }
    Ok(items)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub(crate) terminal: super::terminal::TerminalStyle,
    pub(crate) splits: super::terminal::SplitSettings,
    #[serde(default, skip_serializing_if = "ShortcutOptions::empty")]
    pub(super) key_options: ShortcutOptions,
    pub(crate) general: super::general::General,
    pub(super) accent: usize,
    ui: usize,
    mono: usize,
    pub(super) palette: usize,
    pub dense: bool,
    // Older versions saved counts=true automatically, before there was a switch.
    #[serde(rename = "show_tree_counts")]
    pub counts: bool,
    pub(crate) low_memory: bool,
    pub info_enabled: bool,
    pub(super) status_enabled: bool,
    pub(super) hooks: [bool; 3],
    pub(crate) subagent_split: bool,
    pub(super) agy: super::statusline::agy::Layout,
    pub(super) hook_sound: Option<std::path::PathBuf>,
    #[serde(deserialize_with = "read_bridge_dirs")]
    pub(crate) bridge_dirs: [Option<std::path::PathBuf>; 5],
    pub(super) layouts: Vec<super::native::Profile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) layout_names: Vec<String>,
    pub(super) claude_status: super::statusline::ClaudeStatus,
    pub(crate) notifications: super::integration::Notifications,
    /// 没有保存过时为空，启动时先看看以前的插件里有没有设置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conversation: Option<Conversation>,
    pub(crate) sidebar: super::sidebar::Sidebar,
    #[serde(
        rename = "codex_status",
        alias = "status",
        deserialize_with = "super::statusline::read_status"
    )]
    pub(super) status: Vec<(usize, bool)>,
    pub(super) rail: Vec<(usize, bool)>,
    // Old builds validate the exact length of "info"; let them fall back to their own defaults.
    #[serde(
        rename = "status_info",
        alias = "workspace_info",
        alias = "terminal_info",
        alias = "info",
        deserialize_with = "read_info"
    )]
    pub(super) info: Vec<(usize, bool)>,
    pub shortcuts: Shortcuts,
}
fn read_bridge_dirs<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<[Option<std::path::PathBuf>; 5], D::Error> {
    let mut items = Vec::<Option<std::path::PathBuf>>::deserialize(d)?;
    if !matches!(items.len(), 4 | 5) {
        return Err(serde::de::Error::custom("invalid bridge_dirs length"));
    }
    items.resize(5, None);
    items
        .try_into()
        .map_err(|_| serde::de::Error::custom("invalid bridge_dirs"))
}

fn order(count: usize, visible: usize) -> Vec<(usize, bool)> {
    (0..count).map(|id| (id, id < visible)).collect()
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            terminal: Default::default(),
            splits: Default::default(),
            key_options: Default::default(),
            general: Default::default(),
            accent: 0,
            ui: 0,
            mono: 0,
            palette: 0,
            dense: false,
            counts: false,
            low_memory: false,
            info_enabled: true,
            status_enabled: false,
            hooks: [false, false, false],
            subagent_split: true,
            agy: Default::default(),
            hook_sound: None,
            bridge_dirs: Default::default(),
            layouts: vec![],
            layout_names: vec![],
            claude_status: Default::default(),
            notifications: Default::default(),
            conversation: None,
            sidebar: Default::default(),
            status: order(CODEX_FIELDS.len(), 4),
            rail: vec![(2, true), (0, true), (3, true), (1, true)],
            info: default_info(),
            shortcuts: Default::default(),
        }
    }
}
impl Appearance {
    /// 仅用于首次创建的工作区。`Default` 还负责补全旧配置缺少的字段，不能随新默认值变化。
    pub(crate) fn apply_initial_style(&mut self) {
        self.general.auto_language = true;
        self.use_claude();
        self.terminal.use_initial_preset();
        #[cfg(windows)]
        {
            self.general.face = Some(crate::platform::CODE_FONT.to_owned());
            self.general.mono_face = crate::platform::initial_terminal_font();
        }
    }
    /// 切换到默认 Claude 主题，并把出厂黑底侧栏改为跟随工作台外框（默认与终端同色）。
    fn use_claude(&mut self) {
        self.general.use_claude();
        self.sidebar.follow_frame();
    }
    /// 没有选过主题的旧工作区跟随新的默认主题；选过的保持不变。
    pub(crate) fn adopt_default_theme(&mut self) {
        if self.accent == 0 && self.general.untouched() {
            self.use_claude();
        }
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
            && self.info.len() == INFO_COUNT
            && (0..INFO_COUNT).all(|id| self.info.iter().any(|e| e.0 == id))
            && self.claude_status.valid()
            && self.agy.valid()
            && self.hook_sound.as_ref().is_none_or(|path| {
                crate::local_fs::local_path(path)
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
            })
            && self.layouts.len() <= 24
            && self.layouts.iter().all(|v| v.valid())
            && self.layout_names.len() <= self.layouts.len()
            && self
                .layout_names
                .iter()
                .all(|n| n.chars().count() <= 48 && !n.chars().any(char::is_control))
            && self
                .bridge_dirs
                .iter()
                .flatten()
                .all(|p| crate::local_fs::local_path(p))
            && self.notifications.valid()
            && self.sidebar.valid()
            && self.terminal.valid()
            && self.splits.valid()
            && self.general.valid()
            && self.shortcuts.valid()
            && self.key_options.valid(&self.shortcuts)
    }
    pub(crate) fn conversation(&self) -> Conversation {
        self.conversation.unwrap_or_default()
    }
    pub(crate) fn conversation_mut(&mut self) -> &mut Conversation {
        self.conversation.get_or_insert_default()
    }
    /// 对话模式以前是插件，把它的开关与设置带过来。返回是否有改动。
    pub(crate) fn adopt_conversation(&mut self, data: &std::path::Path) -> bool {
        if self.conversation.is_some() {
            return false;
        }
        self.conversation = Conversation::from_plugin(data);
        self.conversation.is_some()
    }
    pub(crate) fn prune_retired_shortcuts(&mut self) {
        self.shortcuts.prune_retired();
        self.key_options.prune_retired();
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
        p.primary_hover = super::mix(p.primary, 0, 12);
        p.on_primary = 0xffffff;
        p.hover = super::mix(p.panel, p.accent, 8);
        p.pressed = super::mix(p.panel, p.accent, 14);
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
}

#[test]
fn tree_counts_require_opt_in_and_persist() -> anyhow::Result<()> {
    assert!(!Appearance::default().counts);
    let mut appearance: Appearance = serde_json::from_str(r#"{"counts":true,"dense":true}"#)?;
    assert!(!appearance.counts);
    assert!(appearance.dense);
    for enabled in [true, false] {
        appearance.counts = enabled;
        appearance = serde_json::from_value(serde_json::to_value(&appearance)?)?;
        assert_eq!(appearance.counts, enabled);
    }
    Ok(())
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

#[test]
fn custom_terminal_info_upgrades_without_changing_selected_metrics() -> anyhow::Result<()> {
    let mut custom = OLD_DEFAULT.map(|id| (id, id == 8 || id == 6));
    custom.swap(1, 3);
    let mut settings: Appearance =
        serde_json::from_value(serde_json::json!({"terminal_info":custom}))?;
    assert_eq!(settings.info_items().collect::<Vec<_>>(), vec![8, 6]);
    assert!(settings.valid());
    for item in &mut settings.info {
        item.1 = false
    }
    let reloaded: Appearance = serde_json::from_slice(&serde_json::to_vec(&settings)?)?;
    assert!(reloaded.valid() && reloaded.info_items().next().is_none());
    Ok(())
}

#[test]
fn quota_items_join_existing_bars_disabled_and_after_codex() -> anyhow::Result<()> {
    let mut old = INFO_ORDER
        .into_iter()
        .filter(|id| *id < 24)
        .map(|id| (id, matches!(id, 18 | 6)))
        .collect::<Vec<_>>();
    old.reverse();
    let settings: Appearance = serde_json::from_value(serde_json::json!({"workspace_info":old}))?;
    assert!(settings.valid());
    assert_eq!(settings.info_items().collect::<Vec<_>>(), [6, 18]);
    let at = settings.info.iter().position(|e| e.0 == 18).unwrap();
    assert_eq!(settings.info[at + 1], (24, false));
    // 曾经分开的额度项合并为一项，留在首个启用项的位置。
    for count in [26, 27] {
        let mut old = settings.info.clone();
        old.extend((25..count).map(|id| (id, id == 25)));
        let merged: Appearance = serde_json::from_value(serde_json::json!({"status_info":old}))?;
        assert!(merged.valid());
        assert_eq!(merged.info.last(), Some(&(24, true)));
        assert_eq!(merged.info_items().collect::<Vec<_>>(), [6, 18, 24]);
    }
    // 旧版本按固定长度校验旧字段，新字段名让它回到默认值而不是拒绝整个配置。
    let saved = serde_json::to_value(&settings)?;
    assert!(saved.get("workspace_info").is_none() && saved.get("status_info").is_some());
    Ok(())
}

#[test]
fn initial_style_applies_only_to_new_workspaces() -> anyhow::Result<()> {
    use crate::model::Settings;
    let dir = tempfile::tempdir()?;
    let fresh = Settings::load(&dir.path().join("workspace.json"))?;
    let a = &fresh.appearance;
    assert!(fresh.light && a.valid());
    assert!(!a.general.frame);
    // 主题编号优先；旧序号留给退回旧版时使用。
    assert_eq!(a.general.palettes(), (0, 5));
    assert_eq!(a.theme(true).primary, 0xb25435);
    assert_eq!(a.theme(false).bg, 0x141413);
    let terminal = a.terminal_palette(fresh.light);
    assert_eq!(
        (terminal.background, terminal.ansi[2]),
        (0x0c0c0c, 0x16c60c)
    );
    #[cfg(windows)]
    assert_eq!(a.ui_font(), "Consolas");

    let old = Settings::from_bytes(br#"{"version":8,"appearance":{}}"#)?;
    assert!(!old.light);
    assert_eq!(old.appearance.general.palettes(), (0, 5));
    assert_eq!(old.appearance.ui_font(), UI_FONTS[0]);
    assert_eq!(old.appearance.background(false), crate::terminal::BG);
    Ok(())
}
