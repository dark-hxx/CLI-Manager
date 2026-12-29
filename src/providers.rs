mod access;
mod card;
mod common;
mod global;
mod home;
mod navigation;
mod routes;
mod row_menu;
mod settings_import;
use navigation::Surface;
mod details;
mod documents;
mod keys;
use crate::provider::Layer;
mod order;

use crate::{
    editor::tool_icon,
    find::Line,
    model::{Panel, Project, Provider, Settings, Tool},
    settings::Section,
    style::*,
    workspace::{Confirm, Page, Workspace},
};
use gpui::{
    ClipboardItem, Div, FontWeight, Keystroke, MouseButton, MouseDownEvent, ScrollStrategy,
    UniformListScrollHandle, div, prelude::*, px, rgb, uniform_list,
};
use order::ProviderDrag;
use std::{collections::HashMap, ops::Range};

const TOOLS: [Tool; 2] = [Tool::Claude, Tool::Codex];
const GRIP: &str = "GripVertical";

#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) enum Details {
    Full,
    Basic,
    Keys,
    Preview,
    Projects,
}

fn tabs_for(managed: bool) -> &'static [Details] {
    if managed {
        &[
            Details::Basic,
            Details::Preview,
            Details::Keys,
            Details::Full,
        ]
    } else {
        &[Details::Basic, Details::Preview, Details::Projects]
    }
}

#[derive(Default)]
pub struct Catalog {
    access: access::Access,
    relay_review: Option<(Tool, crate::provider::relay::Mode)>,
    relay_tuning: bool,
    target: Option<u64>,
    surface: Surface,
    menu: Option<(u64, usize)>,
    detail_views: HashMap<u64, Details>,
    home: Option<home::Preview>,
    home_epoch: u64,
    home_path: Line,
    home_scroll: gpui::ScrollHandle,
    editing_home: bool,
    home_error: Option<&'static str>,
    checking: bool,
    search: Line,
    common: Option<common::Draft>,
    searching: bool,
    focused: Option<u64>,
    keyboard_focus: bool,
    detail: Option<(u64, Details)>,
    key_dialog: Option<keys::Dialog>,
    layer: Layer,
    document: Option<documents::Document>,
    live: Option<Result<documents::Diff, ()>>,
    scroll: UniformListScrollHandle,
    pub(crate) shell_choice: Option<Tool>,
}

impl Catalog {
    pub(crate) fn clear_target(&mut self) {
        self.target = None;
    }

    fn project<'a>(&self, prefs: &'a Settings) -> Option<&'a Project> {
        // A removed explicit target must never silently redirect writes to the current project.
        prefs.project(self.target.or(prefs.last)?)
    }

    pub fn blur(&mut self) {
        self.relay_review = None;
        self.relay_tuning = false;
        if !self.access.busy() && self.access.dialog.is_some() {
            self.access.dialog = None;
            self.access.epoch += 1;
        }
        self.searching = false;
        self.keyboard_focus = false;
        self.menu = None;
        self.home_epoch += 1;
        self.checking = false;
        self.home = None;
        self.home_error = None;
        self.home_path = Line::default();
        self.editing_home = false;
        if self.surface == Surface::Home {
            self.surface = Surface::Catalog;
        }
        self.detail = None;
        self.document = None;
        self.live = None;
        self.key_dialog = None;
        self.layer = Layer::Effective;
        self.shell_choice = None;
        // 搜索、打开详情和返回都会重置输入焦点，不应顺带销毁通用配置草稿。
        if let Some(draft) = &mut self.common {
            draft.focused = false;
        }
    }

    fn reset_results(&mut self) {
        self.focused = None;
        self.keyboard_focus = false;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn visible(&self, prefs: &Settings, tool: Tool) -> Vec<usize> {
        let query = self.search.query.trim().to_lowercase();
        prefs
            .providers
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                item.tool == tool
                    && (query.is_empty()
                        || item.name.to_lowercase().contains(&query)
                        || item.managed.as_ref().is_some_and(|config| {
                            [
                                &config.model,
                                &config.category,
                                &config.base_url,
                                &config.website,
                                &config.protocol,
                                &config.notes,
                            ]
                            .iter()
                            .any(|field| field.to_lowercase().contains(&query))
                                || config
                                    .active_key()
                                    .is_some_and(|key| key.label.to_lowercase().contains(&query))
                                || config
                                    .claude_roles
                                    .values()
                                    .any(|name| name.to_lowercase().contains(&query))
                                || item
                                    .effective_models(prefs)
                                    .iter()
                                    .any(|model| model.to_lowercase().contains(&query))
                        }))
            })
            .map(|(index, _)| index)
            .collect()
    }
}

impl Workspace {
    fn in_catalog(&self) -> bool {
        self.page == Page::Settings && self.section == Section::Providers
    }

    fn open_details(&mut self, id: u64, cx: &mut Context<Self>) {
        self.reset_input();
        self.catalog.focused = Some(id);
        let view = self
            .catalog
            .detail_views
            .get(&id)
            .copied()
            .unwrap_or(Details::Basic);
        self.catalog.detail = Some((id, view));
        if view == Details::Full {
            self.load_document(false);
        }
        cx.notify();
    }

    fn choose_detail(&mut self, id: u64, tab: Details, cx: &mut Context<Self>) {
        if self.catalog.detail != Some((id, tab)) {
            if !self.leave_document(documents::Leave::Tab(tab), cx) {
                return;
            }
            self.catalog.document = None;
            self.catalog.live = None;
            self.preedit.clear();
            self.cursor = None;
            self.catalog.key_dialog = None;
            self.catalog.layer = Layer::Effective;
            self.catalog.detail_views.insert(id, tab);
            self.catalog.detail = Some((id, tab));
            if tab == Details::Full {
                self.load_document(false);
            }
            cx.notify();
        }
    }

    fn select_provider_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if tool == self.provider_tool || !self.can_leave_provider_editor(cx) {
            return;
        }
        let surface = self.catalog.surface;
        self.reset_input();
        self.catalog.surface = surface;
        self.provider_tool = tool;
        self.catalog.reset_results();
        self.scan_global(cx);
        if surface == Surface::Home {
            self.inspect_provider_home(cx);
        }
        cx.notify();
    }

    fn start_provider_editor(&mut self, tool: Tool, id: Option<u64>, cx: &mut Context<Self>) {
        self.provider_tool = tool;
        self.catalog.focused = id;
        self.edit_provider(id, cx);
    }

    pub(crate) fn catalog_insert(&mut self, text: &str) -> bool {
        if self.in_catalog() && self.catalog.access.dialog.is_some() {
            return true;
        }
        if self.in_catalog()
            && let Some(d) = &mut self.catalog.document
        {
            if d.editable() {
                d.code.insert(text);
            }
            return true;
        }
        if self.in_catalog()
            && let Some(dialog) = &mut self.catalog.key_dialog
        {
            dialog.insert(text, self.prefs.lang);
            return true;
        }
        if self.in_catalog()
            && self.catalog.common_input()
            && let Some(draft) = &mut self.catalog.common
        {
            draft.insert(text, self.prefs.lang);
            return true;
        }
        if self.in_catalog() && self.catalog.editing_home {
            let field = &mut self.catalog.home_path;
            let retained = field.retained(str::len);
            if retained.saturating_add(text.len()) > 4096 || text.chars().any(char::is_control) {
                self.catalog.home_error = Some(self.t(
                    "路径过长或包含换行，请检查输入",
                    "Path is too long or contains a line break.",
                ));
                self.catalog.home = None;
                return true;
            }
            field.insert(text, 4096);
            self.catalog.home = None;
            self.catalog.home_error = None;
            return true;
        }
        if !self.in_catalog() || !self.catalog.searching {
            return self.in_catalog() && self.catalog.common.is_some();
        }
        self.catalog.search.insert(text, 80);
        self.catalog.reset_results();
        true
    }

    pub(crate) fn catalog_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.page == Page::Settings && self.section == Section::Terminal {
            return self.default_shell_key(key, cx);
        }
        if !self.in_catalog() {
            return false;
        }
        if self.catalog.access.dialog.is_some() {
            if key.key == "escape" {
                self.close_access(cx);
            }
            return true;
        }
        if self.catalog.key_dialog.is_some() {
            return self.key_dialog_input(key, cx);
        }
        let name = key.key.as_str();
        if self.catalog.document.is_some() {
            return self.document_key(key, cx);
        }
        let surface_shortcut = key.modifiers.control && matches!(name, "1" | "2" | "3");
        if self.catalog.common_input()
            && !surface_shortcut
            && !(key.modifiers.control && name == "f")
        {
            return self.common_key(key, cx);
        }
        let toggle = self.catalog.detail.map(|(id, _)| id).or_else(|| {
            (self.catalog.surface == Surface::Catalog
                && self.catalog.keyboard_focus
                && self.catalog.menu.is_none()
                && !self.catalog.searching)
                .then_some(self.catalog.focused)
                .flatten()
        });
        if let Some(id) = toggle
            && key.modifiers.control
            && !key.modifiers.alt
            && !key.modifiers.shift
            && matches!(name, "e" | "d")
        {
            self.change_provider_enabled(id, name == "e", cx);
            return true;
        }
        if let Some((id, tab)) = self.catalog.detail {
            match name {
                "escape" => self.reset_input(),
                "n" if tab == Details::Keys && key.modifiers.control => self.edit_api_key(None, cx),
                "tab" | "left" | "right" => {
                    let reverse = name == "left" || (name == "tab" && key.modifiers.shift);
                    let tabs = tabs_for(
                        self.prefs
                            .providers
                            .iter()
                            .any(|p| p.id == id && p.managed.is_some()),
                    );
                    let at = tabs.iter().position(|&t| t == tab).unwrap_or_default();
                    let offset = if reverse { tabs.len() - 1 } else { 1 };
                    self.choose_detail(id, tabs[(at + offset) % tabs.len()], cx);
                }
                _ => return true,
            }
            cx.notify();
            return true;
        }
        if self.catalog.menu.is_some() {
            self.catalog_menu_key(name, cx);
            return true;
        }
        let ctrl = key.modifiers.control;
        if surface_shortcut {
            let next = match name {
                "1" => Surface::Catalog,
                "2" => Surface::Home,
                _ => Surface::Routes,
            };
            self.switch_provider_surface(next, cx);
        } else if self.catalog.editing_home {
            return self.home_path_key(key, cx);
        } else if self.catalog.surface != Surface::Catalog {
            if matches!(name, "left" | "right") && !ctrl {
                self.select_provider_tool(
                    if name == "left" {
                        Tool::Claude
                    } else {
                        Tool::Codex
                    },
                    cx,
                );
            } else {
                return false;
            }
        } else if key.modifiers.shift && name == "f10" {
            let items = &self.prefs.providers;
            let rows = self.catalog.visible(&self.prefs, self.provider_tool);
            if let Some(index) = rows
                .iter()
                .copied()
                .find(|i| Some(items[*i].id) == self.catalog.focused)
                .or_else(|| rows.first().copied())
            {
                self.catalog.focused = Some(items[index].id);
                self.catalog.keyboard_focus = true;
                self.catalog.searching = false;
                self.preedit.clear();
                self.cursor = None;
                self.catalog.menu = Some((items[index].id, 0));
                if let Some(at) = rows.iter().position(|i| *i == index) {
                    self.catalog
                        .scroll
                        .scroll_to_item(at, ScrollStrategy::Nearest);
                }
            }
        } else if ctrl && name == "n" {
            self.start_provider_editor(self.provider_tool, None, cx);
        } else if ctrl && name == "f" {
            self.preedit.clear();
            self.cursor = None;
            self.catalog.searching = true;
            self.catalog.keyboard_focus = false;
            self.catalog.search.select_all();
        } else if !ctrl && matches!(name, "up" | "down" | "enter") {
            self.provider_list_key(key, cx);
        } else if self.catalog.searching {
            match name {
                "escape" => {
                    self.catalog.search = Line::default();
                    self.catalog.reset_results();
                    self.reset_input();
                }
                "tab" => self.reset_input(),
                "a" if ctrl => self.catalog.search.select_all(),
                "v" if ctrl => self.paste(cx),
                "c" if ctrl && self.catalog.search.selected() => {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.catalog.search.selected_text().to_owned(),
                    ));
                }
                "left" | "right" | "home" | "end" | "backspace" | "delete" => {
                    self.catalog.search.edit(name);
                    if matches!(name, "backspace" | "delete") {
                        self.catalog.reset_results();
                    }
                }
                _ => return ctrl,
            }
        } else if !ctrl && matches!(name, "left" | "right") {
            self.select_provider_tool(
                if name == "left" {
                    Tool::Claude
                } else {
                    Tool::Codex
                },
                cx,
            );
        } else {
            return false;
        }
        cx.notify();
        true
    }

    fn provider_list_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let items = &self.prefs.providers;
        let rows = self.catalog.visible(&self.prefs, self.provider_tool);
        if rows.is_empty() {
            return;
        }
        let selected = rows
            .iter()
            .position(|&i| Some(items[i].id) == self.catalog.focused);
        let next = match key.key.as_str() {
            "enter" => {
                let id = items[rows[selected.unwrap_or_default()]].id;
                self.open_details(id, cx);
                return;
            }
            "up" => selected.map_or(rows.len() - 1, |index| index.saturating_sub(1)),
            _ => selected.map_or(0, |index| (index + 1).min(rows.len() - 1)),
        };
        let id = items[rows[next]].id;
        self.catalog.keyboard_focus = true;
        self.catalog.searching = false;
        self.preedit.clear();
        self.cursor = None;
        if key.modifiers.alt
            && let Some(at) = selected
        {
            self.move_provider(items[rows[at]].id, id, cx);
        } else {
            self.catalog.focused = Some(id);
            self.catalog
                .scroll
                .scroll_to_item(next, ScrollStrategy::Nearest);
        }
    }

    fn provider_target(&self) -> Option<&Project> {
        self.catalog.project(&self.prefs)
    }

    pub fn show_providers(&mut self, project: u64, cx: &mut Context<Self>) {
        let Some(item) = self.prefs.project(project) else {
            return;
        };
        let tool = self
            .active()
            .and_then(|id| self.tab(id))
            .filter(|tab| tab.project == project)
            .map(|tab| tab.tool)
            .filter(|tool| TOOLS.contains(tool))
            .or_else(|| item.tool.filter(|tool| TOOLS.contains(tool)))
            .unwrap_or(Tool::Codex);
        self.open_panel(Panel::Providers, cx);
        self.catalog.target = Some(project);
        self.provider_tool = tool;
        cx.notify();
    }

    fn bind_provider(
        &mut self,
        project: u64,
        tool: Tool,
        provider: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if !self.provider_writable(cx) {
            return;
        }
        if self.provider_target().map(|target| target.id) != Some(project)
            || !self.prefs.bind(project, tool, provider)
        {
            self.show(
                self.t(
                    "目标项目不可用或供应商未就绪",
                    "Project unavailable or provider not ready",
                ),
                cx,
            );
            return;
        }
        let name = self
            .prefs
            .project(project)
            .map(|item| item.name.as_str())
            .unwrap_or_default();
        let action = if provider.is_some() {
            self.t("已绑定，仅用于新会话", "Bound for new sessions only")
        } else {
            self.follow_provider_label(tool)
        };
        let message = format!("{name} · {} · {action}", tool.label());
        self.reset_input();
        self.save_provider_change(message, cx);
    }

    fn reset_target_button(&self, p: Theme, cx: &Context<Self>) -> gpui::Stateful<Div> {
        p.icon_button("use-current-project", BACK)
            .tooltip(p.tip(self.t("改为管理当前项目", "Use the active project instead")))
            .on_click(cx.listener(|ui, _, _, cx| {
                ui.catalog.clear_target();
                cx.notify();
            }))
    }

    fn provider_status(&self, item: &Provider, p: Theme) -> Div {
        if !self.prefs.provider_enabled(item.id) {
            p.badge(self.t("已禁用", "Disabled"))
                .text_color(rgb(p.muted))
        } else if !item.ready(self.prefs.common(item.tool)) {
            p.badge(self.t("未就绪", "Not ready"))
                .text_color(rgb(p.red))
        } else if item.managed.is_none() {
            p.badge(self.t("已有配置", "Reference"))
        } else {
            p.badge(self.t("可绑定", "Ready to bind"))
                .text_color(rgb(p.green))
        }
    }

    fn change_provider_enabled(&mut self, id: u64, enabled: bool, cx: &mut Context<Self>) {
        if !enabled && self.catalog.access.current(self.provider_tool, id) {
            self.show(self.provider_binding_hint(id), cx);
            return;
        }
        if !self.in_catalog()
            || !self
                .prefs
                .providers
                .iter()
                .any(|p| p.id == id && p.tool == self.provider_tool)
            || self.catalog.detail.is_some_and(|(active, _)| active != id)
            || self.prefs.provider_enabled(id) == enabled
            || !self.provider_writable(cx)
        {
            return;
        }
        if !self.prefs.set_provider_enabled(id, enabled) {
            self.show(
                self.t(
                    "供应商不可用，或仍被项目、工作区默认或历史会话智能命名使用",
                    "Provider unavailable or in use by projects, workspace defaults or smart session titles.",
                ),
                cx,
            );
            return;
        }
        self.catalog.focused = Some(id);
        let message = if enabled && !self.prefs.can_route(self.provider_tool, id) {
            self.t(
                "供应商已启用，请先补齐配置再绑定",
                "Provider enabled. Complete the settings before binding.",
            )
        } else if enabled {
            self.t(
                "供应商已启用，尚未绑定项目",
                "Provider enabled. No project bound yet.",
            )
        } else {
            self.t(
                "供应商已禁用，配置已保留",
                "Provider disabled. Settings retained.",
            )
        };
        self.save_provider_change(message.into(), cx);
    }

    fn provider_binding_hint(&self, id: u64) -> &'static str {
        if self.prefs.relay(self.provider_tool).ids.contains(&id) {
            return self.t(
                "请先在「路由」中将此供应商移出队列",
                "Remove this provider from the queue under Routing first",
            );
        }
        if self.catalog.access.current(self.provider_tool, id) {
            return self.t(
                "当前全局供应商，请先切换全局配置",
                "Switch the global provider first",
            );
        }
        if self.prefs.history_naming.provider == Some(id) {
            self.t(
                "请先在设置 → 历史会话 → 智能命名中取消此供应商",
                "Clear this provider under Settings → Session history → Smart session titles first",
            )
        } else {
            self.t(
                "请先取消工作区默认和项目绑定",
                "Remove the workspace default and project bindings first",
            )
        }
    }

    fn provider_toggle(
        &self,
        id: u64,
        in_use: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let enabled = self.prefs.provider_enabled(id);
        let hint = if enabled {
            self.t("禁用供应商，保留配置", "Disable and keep settings")
        } else {
            self.t(
                "启用供应商，不自动绑定项目",
                "Enable without binding a project",
            )
        };
        let button = self
            .switch_view(("toggle-provider", id), enabled, p)
            .flex_none();
        if enabled && (in_use || self.catalog.access.current(self.provider_tool, id)) {
            return button
                .opacity(0.45)
                .cursor(gpui::CursorStyle::Arrow)
                .tooltip(p.tip(self.provider_binding_hint(id)));
        }
        let hint = if self.catalog.detail.is_some()
            || (self.catalog.keyboard_focus && self.catalog.focused == Some(id))
        {
            format!("{hint}  Ctrl+{}", if enabled { "D" } else { "E" })
        } else {
            hint.into()
        };
        button
            .tooltip(p.tip(hint))
            .on_click(cx.listener(move |ui, _, _, cx| {
                cx.stop_propagation();
                ui.catalog.keyboard_focus = false;
                ui.change_provider_enabled(id, !enabled, cx);
            }))
    }

    fn provider_delete(
        &self,
        item: &Provider,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let id = item.id;
        let button = p.icon_button(("profile-delete", id), TRASH);
        if self.prefs.provider_in_use(id) || self.catalog.access.current(item.tool, id) {
            button
                .opacity(0.45)
                .cursor(gpui::CursorStyle::Arrow)
                .tooltip(p.tip(self.provider_binding_hint(id)))
        } else {
            button
                .tooltip(p.tip(self.t("删除供应商", "Delete provider")))
                .on_click(cx.listener(move |ui, _, _, cx| ui.ask(Confirm::RemoveProvider(id), cx)))
        }
    }

    fn search_providers(&self, compact: bool, p: Theme, cx: &Context<Self>) -> Div {
        let hint = if compact {
            self.t("搜索供应商", "Search providers")
        } else {
            self.t(
                "搜索供应商、模型、地址、备注或密钥标签",
                "Search names, models, URLs, notes or key labels",
            )
        };
        let search = &self.catalog.search;
        let empty = search.query.is_empty();
        row()
            .w(px(if compact { 210. } else { 340. }))
            .h(px(32.))
            .max_w_full()
            .min_w_0()
            .gap(px(4.))
            .when(self.catalog.searching, |el| {
                el.child(
                    self.line_field(search, hint, p, cx)
                        .h(px(32.))
                        .bg(rgb(p.bg)),
                )
                .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                    ui.reset_input();
                    cx.notify();
                }))
            })
            .when(!self.catalog.searching, |el| {
                el.child(
                    row()
                        .id("focus-provider-search")
                        .cursor_text()
                        .flex_1()
                        .min_w_0()
                        .h(px(32.))
                        .gap(px(6.))
                        .px(px(9.))
                        .rounded_md()
                        .bg(rgb(p.bg))
                        .border_1()
                        .border_color(rgb(p.line))
                        .hover(move |s| s.border_color(rgb(p.muted)))
                        .child(icon(SEARCH, 14., p.muted))
                        .child(
                            text(
                                if empty { hint } else { &search.query },
                                13.,
                                if empty { p.muted } else { p.text },
                            )
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|ui, e: &MouseDownEvent, window, cx| {
                                window.focus(&ui.focus, cx);
                                ui.catalog.searching = true;
                                ui.catalog.keyboard_focus = false;
                                ui.catalog.search.press(e.position);
                                cx.notify();
                            }),
                        ),
                )
            })
            .when(!empty, |el| {
                el.child(
                    p.icon_button("clear-provider-search", CROSS)
                        .tooltip(p.tip(self.t("清除搜索", "Clear search")))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.reset_input();
                            ui.catalog.search = Line::default();
                            ui.catalog.reset_results();
                            ui.catalog.searching = true;
                            cx.notify();
                        })),
                )
            })
    }

    pub(crate) fn provider_catalog(
        &self,
        p: Theme,
        width: f32,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        let compact = width < 800.;
        let tool = self.provider_tool;
        let heading = self.settings_heading(
            self.t("供应商", "Providers"),
            self.t(
                "按 CLI 管理供应商、配置目录和新会话的路由。已有会话不受影响。",
                "Manage providers, CLI homes and routing for new sessions. Running sessions are unchanged.",
            ),
            p, cx,
        ).child(row().gap(px(10.)).flex_none()
        .child(self.provider_navigation(p,cx))
        .child(div().flex_1())
        .when(self.catalog.surface == Surface::Catalog,
            |el| el.child(self.search_providers(compact, p,cx))));
        let tabs = p
            .segmented()
            .self_start()
            .max_w_full()
            .flex_wrap()
            .children(TOOLS.map(|candidate| {
                let active = tool == candidate;
                p.segment(format!("catalog-tool-{}", candidate.command()), "", active)
                    .aria_label(candidate.label())
                    .gap(px(8.))
                    .h(px(32.))
                    .text_size(gpui::rems(13. / 16.))
                    .child(
                        row()
                            .when(!active, |el| el.opacity(0.58))
                            .child(tool_icon(candidate, p)),
                    )
                    .child(candidate.label())
                    .on_click(
                        cx.listener(move |ui, _, _, cx| ui.select_provider_tool(candidate, cx)),
                    )
            }));
        let page = col().flex_1().min_h_0().min_w_0().child(heading);
        let body = col()
            .flex_1()
            .min_h_0()
            .gap(px(if compact { 8. } else { 14. }))
            .px(px(if compact { 14. } else { 36. }))
            .py(px(if compact { 10. } else { 16. }))
            .child(row().gap(px(6.)).flex_none().child(tabs).when(
                self.catalog.surface == Surface::Catalog,
                |el| {
                    el.child(div().flex_1())
                        .child(
                            p.button("cc-import", "")
                                .child(icon("Download", 14., p.sub))
                                .child(self.t("导入", "Import"))
                                .tooltip(p.tip(
                                    self.t("从 CC Switch 数据库导入", "Import from CC Switch"),
                                ))
                                .on_click(cx.listener(|ui, _, _, cx| ui.pick_cc_switch(cx))),
                        )
                        .child(
                            p.icon_button("refresh-catalog", REFRESH)
                                .tooltip(p.tip(self.t(
                                    "刷新目录和当前全局供应商",
                                    "Refresh catalog and global provider",
                                )))
                                .when(self.catalog.access.loading, |el| el.opacity(0.5))
                                .when(!self.catalog.access.loading, |el| {
                                    el.on_click(cx.listener(|ui, _, _, cx| ui.refresh_catalog(cx)))
                                }),
                        )
                },
            ));
        match self.catalog.surface {
            Surface::Home => return page.child(body.child(self.provider_home(p, cx))),
            Surface::Routes => return page.child(body.child(self.provider_routes(p, cx))),
            Surface::Catalog => {}
        }
        // 小窗口或校验提示占用高度时，仍可滚到供应商卡片。
        let body = body
            .id("provider-catalog-body")
            .overflow_y_scroll()
            .child(self.common_panel(tool, height, p, cx));
        let indices = self.catalog.visible(&self.prefs, tool);
        let count = indices.len();
        let filtering = !self.catalog.search.query.trim().is_empty();
        let can_reorder = !filtering && count > 1;
        let summary = if filtering {
            let total = self
                .prefs
                .providers
                .iter()
                .filter(|item| item.tool == tool)
                .count();
            format!("{} {count} / {total}", self.t("匹配", "Matches:"))
        } else {
            format!(
                "{} {count} {}",
                self.t("共", "Total:"),
                self.t("个供应商", "providers")
            )
        };
        let actions = row()
            .flex_none()
            .mt(px(4.))
            .gap(px(8.))
            .child(text(summary, 13., p.muted).min_w_0().truncate())
            .when(filtering && !compact, |el| {
                el.child(
                    text(
                        self.t("清除搜索后可排序", "Clear search to reorder"),
                        12.,
                        p.muted,
                    )
                    .min_w_0()
                    .truncate(),
                )
            })
            .child(div().flex_1())
            .child(
                p.button("add-reference", "")
                    .child(icon(FILE, 14., p.sub))
                    .child(self.t("引用已有配置", "Reference"))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.provider_tool = tool;
                        ui.catalog.search = Line::default();
                        ui.catalog.reset_results();
                        ui.edit_reference(None, cx);
                    })),
            )
            .child(
                p.primary("add-catalog-provider")
                    .h(px(32.))
                    .px(px(10.))
                    .gap(px(6.))
                    .text_size(px(13.))
                    .child(icon(ADD, 14., p.on_primary))
                    .child(self.t("新增供应商", "Add provider"))
                    .on_click(
                        cx.listener(move |ui, _, _, cx| ui.start_provider_editor(tool, None, cx)),
                    ),
            );
        let body = body.child(actions);
        let body = if count == 0 {
            let (title, hint) = if filtering {
                (
                    self.t("没有匹配的供应商", "No matching providers"),
                    self.t(
                        "换个名称或切换 CLI 再试。",
                        "Try another name or switch CLI.",
                    ),
                )
            } else {
                (
                    self.t("还没有供应商", "No providers yet"),
                    self.t(
                        "点击「新增供应商」填写 API 地址和模型。保存后可补充密钥。",
                        "Add a provider with its API URL and model. A key can be added later.",
                    ),
                )
            };
            body.child(
                col()
                    .min_h(px(126.))
                    .id("provider-empty")
                    .overflow_y_scroll()
                    .items_center()
                    .py(px(18.))
                    .px(px(12.))
                    .gap(px(4.))
                    .rounded_lg()
                    .bg(rgb(p.rail))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(text(title, 15., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(text(hint, 13., p.muted).text_center())
                    .when(!filtering, |el| {
                        el.child(
                            p.primary("empty-add-provider")
                                .h(px(30.))
                                .mt(px(6.))
                                .text_size(px(13.))
                                .child(icon(ADD, 14., p.on_primary))
                                .child(self.t("新增供应商", "Add provider"))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.start_provider_editor(tool, None, cx)
                                })),
                        )
                    }),
            )
        } else {
            let mut counts = HashMap::<u64, usize>::new();
            for id in self
                .prefs
                .projects
                .iter()
                .filter_map(|project| project.provider(tool))
            {
                *counts.entry(id).or_default() += 1;
            }
            body.child(
                uniform_list(
                    "provider-catalog-list",
                    count,
                    cx.processor(move |ui, range: Range<usize>, _, cx| {
                        range
                            .map(|index| {
                                let item = &ui.prefs.providers[indices[index]];
                                let links = counts.get(&item.id).copied().unwrap_or_default();
                                let handle = can_reorder.then_some(index);
                                ui.provider_card(item, handle, links, p, cx)
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.catalog.scroll)
                .flex_1()
                .min_h(px(96.))
                .on_drag_move(cx.listener(Self::scroll_provider_drag)),
            )
        };
        page.child(body)
    }

    fn current_tag(&self, p: Theme) -> Div {
        p.badge(self.t("已绑定", "Bound"))
            .rounded_full()
            .bg(rgb(p.primary))
            .text_color(rgb(p.on_primary))
    }

    pub fn providers_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.provider_tool;
        let project = self.provider_target().map(|item| item.id);
        let current = self.provider_target().and_then(|item| item.provider(tool));
        let project_name = self
            .provider_target()
            .map(|item| item.name.as_str())
            .unwrap_or_else(|| self.t("未选择项目", "No project selected"));
        let title = row()
            .flex_none()
            .gap(px(6.))
            .child(p.symbol(symbols::FILES, 15.))
            .child(text(self.t("目标项目", "Target"), 11., p.muted).flex_none())
            .child(
                text(project_name, 12., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .id("provider-target-name")
                    .tooltip(p.tree_tip(project_name)),
            )
            .when(
                self.catalog.target.is_some() && self.catalog.target != self.project_id(),
                |el| el.child(self.reset_target_button(p, cx)),
            )
            .child(
                p.button("manage-providers", "")
                    .h(px(27.))
                    .text_size(px(12.))
                    .px(px(8.))
                    .child(icon(GEAR, 14., p.sub))
                    .child(self.t("管理", "Manage"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.section = Section::Providers;
                        ui.catalog.surface = Surface::Catalog;
                        ui.catalog.search = Line::default();
                        ui.catalog.reset_results();
                        ui.navigate(Page::Settings, cx);
                    })),
            );
        let tools = p.segmented().children(TOOLS.map(|candidate| {
            let active = candidate == tool;
            p.segment(format!("switch-{}", candidate.label()), "", active)
                .aria_label(candidate.label())
                .flex_1()
                .min_w_0()
                .px(px(4.))
                .gap(px(5.))
                .text_size(gpui::rems(11. / 16.))
                .child(tool_icon(candidate, p))
                .child(div().min_w_0().truncate().child(candidate.label()))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.provider_tool = candidate;
                    cx.notify();
                }))
        }));
        let indicator = |active| {
            row()
                .size(px(15.))
                .rounded_full()
                .justify_center()
                .flex_none()
                .border_1()
                .border_color(rgb(if active { p.accent } else { p.muted }))
                .when(active, |el| el.child(dot(p.accent)))
        };
        let entries: Vec<_> = self
            .prefs
            .providers
            .iter()
            .filter(|profile| profile.tool == tool)
            .collect();
        let list = col()
            .id("provider-list")
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .gap(px(6.))
            .when_some(project, |el, project| {
                el.child(
                    p.panel_card(current.is_none())
                        .flex_row()
                        .items_center()
                        .id("follow")
                        .cursor_pointer()
                        .gap(px(8.))
                        .px(px(10.))
                        .h(px(36.))
                        .hover(move |s| s.border_color(rgb(p.accent)))
                        .child(indicator(current.is_none()))
                        .child(text(self.follow_provider_label(tool), 12., p.text).truncate())
                        .when_some(
                            self.prefs
                                .default_provider(tool)
                                .and_then(|id| self.prefs.providers.iter().find(|p| p.id == id)),
                            |el, default| {
                                el.child(text(&default.name, 12., p.accent).min_w_0().truncate())
                            },
                        )
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.bind_provider(project, tool, None, cx)
                        })),
                )
            })
            .when(entries.is_empty(), |el| {
                let hint = self.t(
                    "先新增供应商，再在此处绑定到项目。",
                    "Create a provider, then bind it to this project.",
                );
                el.child(
                    col()
                        .gap(px(6.))
                        .p(px(12.))
                        .flex_none()
                        .child(
                            text(self.t("还没有供应商", "No providers yet"), 13., p.text)
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(text(hint, 12., p.muted).line_height(px(18.))),
                )
            })
            .children(entries.into_iter().map(|item| {
                let id = item.id;
                let active = current == Some(id);
                let enabled = self.prefs.provider_enabled(id);
                let ready = enabled && item.ready(self.prefs.common(item.tool));
                p.panel_card(active)
                    .flex_row()
                    .items_center()
                    .gap(px(2.))
                    .pr(px(5.))
                    .when(project.is_some() && ready, |el| {
                        el.hover(move |s| s.border_color(rgb(p.accent)))
                    })
                    .child(
                        row()
                            .id(("bind-provider", id))
                            .pl(px(10.))
                            .py(px(8.))
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.))
                            .when_some(project.filter(|_| ready), |el, project| {
                                el.cursor_pointer()
                                    .child(indicator(active))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.bind_provider(project, tool, Some(id), cx)
                                    }))
                            })
                            .child(
                                col()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(3.))
                                    .child(
                                        text(&item.name, 12., p.text)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate()
                                            .id("profile-name")
                                            .tooltip(p.tip(item.name.clone())),
                                    )
                                    .child(
                                        text(
                                            if !enabled {
                                                self.t(
                                                    "已禁用 · 前往管理启用",
                                                    "Disabled · Enable in Manage",
                                                )
                                                .into()
                                            } else if ready {
                                                item.summary(self.prefs.common(item.tool))
                                            } else {
                                                self.t(
                                                    "未就绪 · 请编辑配置",
                                                    "Not ready · Edit settings",
                                                )
                                                .into()
                                            },
                                            11.,
                                            if !enabled {
                                                p.muted
                                            } else if ready {
                                                p.sub
                                            } else {
                                                p.red
                                            },
                                        )
                                        .truncate(),
                                    ),
                            ),
                    )
                    .child(
                        p.icon_button(("profile-edit", id), PEN)
                            .tooltip(p.tip(self.t("编辑供应商", "Edit provider")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.start_provider_editor(tool, Some(id), cx)
                            })),
                    )
                    .child(self.provider_delete(item, p, cx))
            }));
        col()
            .flex_1()
            .min_h_0()
            .gap(px(9.))
            .p(px(10.))
            .child(tools)
            .child(
                p.panel_card(false)
                    .px(px(9.))
                    .py(px(7.))
                    .gap(px(3.))
                    .child(title)
                    .when_some(self.provider_target(), |el, target| {
                        let path = target.path.display().to_string();
                        el.child(
                            text(&path, 11., p.muted)
                                .id("provider-target-path")
                                .truncate()
                                .flex_none()
                                .tooltip(p.tip(path)),
                        )
                    }),
            )
            .child(list)
            .child(
                text(
                    if project.is_some() {
                        self.t(
                            "仅绑定到目标项目，新会话使用此选择。",
                            "Only new sessions in the target project use this choice.",
                        )
                    } else {
                        self.t(
                            "打开项目后可切换供应商。",
                            "Open a project to switch providers.",
                        )
                    },
                    12.,
                    p.muted,
                )
                .flex_none()
                .line_height(px(18.)),
            )
            .child(
                p.button("new-provider", "")
                    .child(icon(ADD, 16., p.accent))
                    .child(self.t("新增供应商", "Add provider"))
                    .on_click(
                        cx.listener(move |ui, _, _, cx| ui.start_provider_editor(tool, None, cx)),
                    ),
            )
            .when_some(project, |el, project| {
                let switch = self.project_id() != Some(project);
                el.child(
                    p.primary("launch-configured")
                        .child(icon(TERMINAL, 16., p.on_primary))
                        .child(format!(
                            "{} {}",
                            if switch {
                                self.t("切换项目并新开", "Switch & start")
                            } else {
                                self.t("新开", "Start")
                            },
                            tool.label()
                        ))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if ui.provider_target().map(|item| item.id) != Some(project) {
                                return;
                            }
                            if ui.project_id() != Some(project) {
                                ui.choose(project, cx);
                            }
                            if ui.project_id() == Some(project) {
                                ui.launch(tool, false, cx);
                            }
                        })),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_target_does_not_switch_or_redirect_to_the_current_project() {
        let mut prefs = Settings::default();
        let first = prefs.select("first".into());
        let current = prefs.select("current".into());
        let mut catalog = Catalog {
            target: Some(first),
            ..Default::default()
        };
        catalog.blur();
        assert_eq!(catalog.project(&prefs).unwrap().id, first);
        assert_eq!(prefs.last, Some(current));
        prefs.projects.retain(|project| project.id != first);
        assert!(catalog.project(&prefs).is_none());
        catalog.clear_target();
        assert_eq!(catalog.project(&prefs).unwrap().id, current);
    }

    #[test]
    fn search_uses_managed_metadata_but_never_document_content() {
        let mut managed = crate::provider::Managed::new(Tool::Codex);
        managed.model = "Small-TEST".into();
        managed.category = "自建".into();
        managed.notes = "Internal note".into();
        managed
            .keys
            .push(crate::provider::ProviderKey::first(vec![1]));
        managed.keys[0].label = "Team key".into();
        managed.base_url = "https://example.invalid/v1".into();
        managed.document = "hidden content".into();
        let mut prefs = Settings::default();
        prefs.providers = vec![Provider {
            id: 1,
            name: "Local".into(),
            tool: Tool::Codex,
            target: String::new(),
            managed: Some(managed),
        }];
        let mut catalog = Catalog::default();
        for query in [
            "small-test",
            "自建",
            "EXAMPLE.INVALID",
            "internal NOTE",
            "team KEY",
        ] {
            catalog.search = Line::from_text(query.into());
            assert_eq!(catalog.visible(&prefs, Tool::Codex), [0]);
        }
        catalog.search = Line::from_text("hidden content".into());
        assert!(catalog.visible(&prefs, Tool::Codex).is_empty());
        let managed = prefs.providers[0].managed.as_mut().unwrap();
        managed.model.clear();
        managed.document = "model = 'shared'".into();
        managed.mapping = r#"{"shared":"routed-model"}"#.into();
        catalog.search = Line::from_text("routed".into());
        assert_eq!(catalog.visible(&prefs, Tool::Codex), [0]);
    }

    #[test]
    fn provider_search_excludes_legacy_paths_and_other_tools() {
        let mut prefs = Settings::default();
        prefs.providers = vec![
            Provider {
                id: 1,
                tool: Tool::Codex,
                name: "团队 Alpha".into(),
                target: "a".into(),
                managed: None,
            },
            Provider {
                id: 2,
                tool: Tool::Claude,
                name: "团队 Alpha".into(),
                target: "a.json".into(),
                managed: None,
            },
            Provider {
                id: 3,
                tool: Tool::Codex,
                name: "Other".into(),
                target: "Alpha".into(),
                managed: None,
            },
        ];
        let mut catalog = Catalog::default();
        catalog.search.insert("  aLpHa  ", 80);
        let ids = |tool| {
            catalog
                .visible(&prefs, tool)
                .into_iter()
                .map(|index| prefs.providers[index].id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(Tool::Codex), [1]);
        assert_eq!(ids(Tool::Claude), [2]);
        catalog.search.select_all();
        catalog.search.insert("团", 80);
        assert_eq!(catalog.visible(&prefs, Tool::Codex).len(), 1);
        catalog.search.insert("员", 80);
        assert_eq!(catalog.visible(&prefs, Tool::Codex).len(), 0);
    }
}
