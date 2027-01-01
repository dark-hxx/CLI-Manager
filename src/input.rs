mod commands;
mod paste;
mod routing;
pub(crate) use commands::Commands;
use paste::PasteKind;
pub(crate) use paste::PendingPaste;
pub(crate) use paste::clipboard_image;
pub(crate) use paste::images::{decode_picture, load_image};
pub(crate) use routing::HeldEnter;

use std::{ops::Range, path::Path};

use crate::{
    model::{Panel, Tool},
    workspace::{Page, Workspace},
};
use alacritty_terminal::grid::Scroll;
use gpui::{
    Bounds, ClipboardItem, Context, EntityInputHandler, KeyDownEvent, MouseButton, MouseUpEvent,
    NavigationDirection, Pixels, Point, UTF16Selection, Window,
};

fn mouse_tab_back(button: MouseButton, tabs: usize) -> Option<bool> {
    match button {
        MouseButton::Navigate(direction) if tabs >= 2 => {
            Some(direction == NavigationDirection::Back)
        }
        _ => None,
    }
}

pub(crate) fn ai_path(relative: &Path, folder: bool) -> Option<String> {
    if relative
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    let path = relative.to_str()?.replace('\\', "/");
    let path = path.trim_matches('/');
    let suffix = if folder && !path.is_empty() { "/" } else { "" };
    Some(format!("@{path}{suffix}"))
}

// Application bindings use the historical Ctrl token on disk. A real Mac Ctrl
// chord is not a Command shortcut and must reach the foreground terminal.
fn application_key(event: &KeyDownEvent, mac: bool) -> Option<KeyDownEvent> {
    let m = event.keystroke.modifiers;
    if !mac || !m.platform || m.control {
        return None;
    }
    let mut mapped = event.clone();
    mapped.keystroke.modifiers.platform = false;
    mapped.keystroke.modifiers.control = true;
    Some(mapped)
}

#[test]
fn mac_command_preserves_physical_control_and_repeat() {
    let mut event = KeyDownEvent {
        keystroke: gpui::Keystroke::parse("cmd-c").unwrap(),
        is_held: true,
        prefer_character_input: false,
    };
    let app = application_key(&event, true).unwrap();
    assert!(app.is_held && app.keystroke.modifiers.control);
    assert!(!app.keystroke.modifiers.platform);
    assert!(application_key(&event, false).is_none());
    event.keystroke = gpui::Keystroke::parse("ctrl-c").unwrap();
    assert!(application_key(&event, true).is_none());
    assert_eq!(
        crate::keys::encode(&event.keystroke, Default::default()),
        Some(vec![3])
    );
}

impl Workspace {
    pub(crate) fn mouse_tab_shortcut(
        &mut self,
        event: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(back) =
            mouse_tab_back(event.button, self.tabs.iter().filter(|t| !t.parked).count())
        else {
            return;
        };
        if self.restoring
            || self.active().is_none()
            || self.menu.is_some()
            || self.plugins.popup.is_some()
            || self.tree_edit.is_some()
            || self.find.is_some()
            || !self.preedit.is_empty()
            || self.selecting.is_some()
            || self.dragging.is_some()
            || self.picking
            || cx.has_active_drag()
        {
            return;
        }
        self.cycle(back, cx);
        cx.stop_propagation();
    }

    fn copy_ai_path_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !(self.in_files() || self.file_pane_visible())
            || !self.files.editing()
            || self
                .prefs
                .appearance
                .shortcut_action(&event.keystroke, false)
                != Some("copy-ai")
        {
            return false;
        }
        if self.file_pane_visible() && self.files.typing {
            if self.files.active_diff.is_some() {
                return true;
            }
            if !event.is_held {
                self.copy_document_reference(false, cx);
            }
            return true;
        }
        let Some((path, folder)) = self
            .work_scope()
            .and_then(|(id, _)| self.files.shortcut_target(id))
        else {
            return false;
        };
        if !event.is_held {
            if let Some(value) = ai_path(path, folder) {
                cx.write_to_clipboard(ClipboardItem::new_string(value));
                self.show(self.t("AI 路径已复制", "AI path copied"), cx);
            } else {
                self.show(self.t("无法复制此路径", "Cannot copy this path"), cx);
            }
        }
        true
    }

    pub fn new_shell(&mut self, cx: &mut Context<Self>) {
        if self.prefs.last.is_none() {
            self.new_project(None, cx);
        } else {
            self.launch(self.project_shell(), false, cx);
        }
    }

    fn configured_key(
        &mut self,
        action: &str,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let active = self.active();
        if action == "copy-ai" {
            return false;
        }
        let scroll = matches!(action, "up" | "down" | "top" | "bottom");
        if event.is_held && !scroll {
            return true;
        }
        match action {
            "fullscreen" => self.toggle_fullscreen(window, cx),
            "prev" | "next" if self.page == Page::Desk => {
                // 原有 Alt + 方向键分屏焦点优先，不在一次按键中同时切换标签。
                if key.modifiers.alt
                    && matches!(key.key.as_str(), "left" | "right")
                    && self.current().is_some_and(|l| l.split())
                {
                    return false;
                }
                self.cycle(action == "prev", cx);
            }
            "b" if self.page != Page::Settings => self.toggle_sidebar(window, cx),
            "sessions" if self.page == Page::Sessions => self.focus_global_history(cx),
            "sessions" => self.open_sessions(None, cx),
            "palette" => self.open_commands(cx),
            "templates" => self.open_quick_templates(cx),
            "e" | "g" | "p" => self.toggle_panel(
                match action {
                    "e" => Panel::Files,
                    "g" => Panel::Git,
                    _ => Panel::Providers,
                },
                cx,
            ),
            "t" => self.new_shell(cx),
            "d" if active.is_some() => self.split(cx),
            "w" if let Some(id) = active => self.request_close(id, cx),
            "c" if active.is_some() => self.copy(cx),
            "f" if active.is_some_and(|id| self.chat_shown(id)) => self.show(
                self.t(
                    "对话视图暂不支持搜索，请切到终端或历史会话",
                    "Search is not available in the conversation view. Use the terminal or history.",
                ),
                cx,
            ),
            "f" if active.is_some() => self.open_find(cx),
            "v" if active.is_some() => {
                if key.modifiers.control && key.modifiers.shift && key.key == "v" {
                    self.paste_clipboard(PasteKind::Quoted, cx);
                } else {
                    self.paste(cx);
                }
            }
            _ if scroll => {
                let Some(session) = active
                    .filter(|id| !self.chat_shown(*id))
                    .and_then(|id| self.session(id))
                else {
                    return false;
                };
                if session
                    .mode()
                    .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
                {
                    return false;
                }
                session.scroll(match action {
                    "up" => Scroll::PageUp,
                    "down" => Scroll::PageDown,
                    "top" => Scroll::Top,
                    _ => Scroll::Bottom,
                });
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    pub fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.restoring {
            cx.stop_propagation();
            return;
        }
        if self.plugins.popup.is_some() {
            if !self.live_input_key(event, cx) {
                self.plugin_popup_key(&event.keystroke.key, event.is_held, cx);
            }
            cx.stop_propagation();
            return;
        }
        let mapped = application_key(event, cfg!(target_os = "macos"));
        let command = mapped.is_some();
        let event = mapped.as_ref().unwrap_or(event);
        let key = &event.keystroke;
        let name = key.key.as_str();
        let m = key.modifiers;
        if name == "enter" && !event.is_held {
            self.release_enter();
        }
        if self.confirm.is_none() && self.picture_key(event, cx) {
            cx.stop_propagation();
            return;
        }
        if self.confirm.is_none() && self.mermaid_zoom_key(event, cx) {
            cx.stop_propagation();
            return;
        }
        if self.confirm.is_some() {
            if name == "escape" && matches!(self.confirm, Some(crate::workspace::Confirm::Reopen)) {
                cx.stop_propagation();
                return;
            }
            if !event.is_held && matches!(name, "enter" | "escape") {
                self.answer(name == "enter", window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if event.prefer_character_input
            || !self.preedit.is_empty()
            || m.platform
            || (m.alt && matches!(name, "f4" | "space" | "tab"))
        {
            return;
        }
        if command
            && name == "q"
            && self.preferences.recording.is_none()
            && !m.shift
            && !m.alt
            && self
                .prefs
                .appearance
                .shortcut_action(key, self.active().is_some())
                .is_none()
        {
            if !event.is_held && self.allow_window_close(window, false, cx) {
                window.remove_window();
            }
            cx.stop_propagation();
            return;
        }
        if name == "escape" && cx.stop_active_drag(window) {
            self.tree_drop = None;
            self.drop_hint = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.on_plugin_page() && self.commands.is_none() && self.menu.is_none() {
            if self.market_key(event, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.quick_target().is_some() {
            if self.quick_template_key(key, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.menu.is_some() {
            if !event.is_held || matches!(name, "up" | "down") {
                self.menu_key(name, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.commands.is_some() {
            if m.control
                || m.alt
                || self.prefs.appearance.shortcut_action(key, false) == Some("palette")
                || matches!(
                    name,
                    "escape"
                        | "enter"
                        | "up"
                        | "down"
                        | "left"
                        | "right"
                        | "home"
                        | "end"
                        | "delete"
                        | "backspace"
                        | "tab"
                )
            {
                self.command_key(event, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.files.naming() && self.in_files() {
            if self.files_key(key, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.find.is_some() || self.editor.is_some() || self.tree_edit.is_some() {
            // Windows only calls TranslateMessage for unhandled keydowns.
            if m.control
                || (self.editor.is_some()
                    && matches!(name, "up" | "down" | "pageup" | "pagedown" | "f4"))
                || matches!(
                    name,
                    "enter"
                        | "escape"
                        | "backspace"
                        | "delete"
                        | "left"
                        | "right"
                        | "home"
                        | "end"
                        | "tab"
                )
            {
                if self.tree_edit.is_some() {
                    self.tree_key(key, cx);
                } else if self.editor.is_some() {
                    self.editor_key(key, cx);
                } else {
                    self.find_key(key, cx);
                }
                cx.stop_propagation();
            }
            return;
        }
        if self.agents.reading && self.page == Page::Desk && !m.control && !m.alt {
            self.agent_read_key(name, cx);
            cx.stop_propagation();
            return;
        }
        if self.chat_key(event, cx) {
            cx.stop_propagation();
            return;
        }
        if self.general_key(key, cx) || self.terminal_theme_key(key, cx) {
            cx.stop_propagation();
            return;
        }
        if self.preferences.dropdown.is_some() && matches!(name, "escape" | "tab") {
            self.preferences.dropdown = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if cfg!(target_os = "macos")
            && !command
            && m.control
            && name != "tab"
            && let Some(id) = self.active()
        {
            // CLI-Manager also accepts the physical Ctrl variants for search and paste.
            let handled = match (m.alt, m.shift, name) {
                (false, false, "f") => self.configured_key("f", event, window, cx),
                (false, _, "v") => self.configured_key("v", event, window, cx),
                (false, false, "o") if self.page == Page::Desk && self.focus.is_focused(window) => {
                    self.terminal_key(id, event, cx)
                }
                (false, false, "o") if self.page == Page::Desk => {
                    self.pick(cx);
                    true
                }
                _ => self.terminal_key(id, event, cx),
            };
            if handled {
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        let action = self
            .prefs
            .appearance
            .shortcut_action(key, self.active().is_some());
        // 设置内先让快捷键录制器消费；工作台全局搜索优先于历史页自身的搜索框。
        if self.page != Page::Settings
            && let Some(global @ ("palette" | "sessions")) = action
            && self.configured_key(global, event, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.status_key(key, cx)
            || self.target_key(key, cx)
            || self.preference_key(key, cx)
            || self.backup_key(key, cx)
            || self.pricing_key(key, cx)
            || self.history_source_key(key, cx)
            || self.sessions_key(key, cx)
            || self.proxy_key(key, cx)
            || self.copy_ai_path_key(event, cx)
            || self.files_key(key, cx)
            || self.template_key(key, cx)
            || self.catalog_key(key, cx)
            || self.git_key(key, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.page == Page::Settings {
            if name == "escape" && !event.is_held {
                self.leave_settings_for(None, cx);
            } else if self.prefs.appearance.shortcut_action(key, false) == Some("fullscreen")
                && !event.is_held
            {
                self.toggle_fullscreen(window, cx);
            } else if !m.control && !m.alt && !matches!(name, "escape" | "tab" | "enter") {
                return;
            }
            cx.stop_propagation();
            return;
        }
        if let Some(action) = action
            && self.configured_key(action, event, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if name == "v" && m.alt && !m.control && !m.shift && self.paste_target().is_some() {
            if !event.is_held {
                self.paste_clipboard(PasteKind::Image, cx);
            }
            cx.stop_propagation();
            return;
        }
        if m.control && !m.alt {
            let handled = match (m.shift, name) {
                (false, "o") => {
                    if self.page == Page::Desk
                        && self.active().is_some()
                        && self.focus.is_focused(window)
                        && let Some(id) = self.active()
                    {
                        self.terminal_key(id, event, cx)
                    } else {
                        self.pick(cx);
                        true
                    }
                }
                (false, ",") => {
                    self.open_settings(cx);
                    true
                }
                (_, "tab") => {
                    self.cycle(m.shift, cx);
                    true
                }
                (_, "=" | "+") => {
                    self.zoom(1, cx);
                    true
                }
                (_, "-") => {
                    self.zoom(-1, cx);
                    true
                }
                (false, "0") => {
                    self.zoom(0, cx);
                    true
                }
                (false, "v") if self.active().is_some() => {
                    if !event.is_held {
                        self.paste(cx);
                    }
                    true
                }
                (false, n) if n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9') => {
                    let idx = (n.as_bytes()[0] - b'1') as usize;
                    if let Some(id) = self
                        .project_rows()
                        .iter()
                        .filter_map(|row| row.id())
                        .nth(idx)
                    {
                        self.choose(id, cx);
                    }
                    true
                }
                (true, "1" | "2") | (_, "!" | "@") if self.prefs.last.is_some() => {
                    if !event.is_held {
                        self.launch(
                            if matches!(name, "1" | "!") {
                                Tool::Codex
                            } else {
                                Tool::Claude
                            },
                            false,
                            cx,
                        );
                    }
                    true
                }
                _ => false,
            };
            if handled {
                cx.stop_propagation();
                return;
            }
        }
        if name == "escape" && self.page != Page::Desk {
            self.navigate(Page::Desk, cx);
            cx.stop_propagation();
            return;
        }
        let Some(id) = self.active() else {
            return;
        };
        if m.alt
            && !m.control
            && !m.shift
            && let Some(group) = self.current().filter(|w| w.split())
        {
            use crate::layout::Edge;
            let edge = match name {
                "left" => Some(Edge::Left),
                "right" => Some(Edge::Right),
                "up" => Some(Edge::Top),
                "down" => Some(Edge::Bottom),
                _ => None,
            };
            if let Some(edge) = edge {
                if let Some(target) = group.neighbor(edge) {
                    self.select_tab(target, cx);
                }
                cx.stop_propagation();
                return;
            }
        }
        if command {
            // Never encode an unhandled Command chord as a PTY control byte.
            if !m.alt && !m.shift && matches!(name, "c" | "a") {
                if !event.is_held {
                    if name == "c" {
                        self.copy(cx);
                    } else if let Some(tab) = self.tab(id)
                        && let Some(session) = tab.session()
                    {
                        session.edit_key(key, tab.tool);
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.terminal_key(id, event, cx) {
            cx.stop_propagation();
            cx.notify();
        }
    }
}

// Windows 的 WM_CHAR 和 IME 提交统一走此处；KeyDown 仅处理控制键，避免一个字符输入两次。
impl EntityInputHandler for Workspace {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<_> = self.preedit.encode_utf16().collect();
        let start = range.start.min(units.len());
        let end = range.end.clamp(start, units.len());
        *actual = Some(start..end);
        Some(String::from_utf16_lossy(&units[start..end]))
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let pos = self.preedit.encode_utf16().count();
        Some(UTF16Selection {
            range: pos..pos,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.preedit.is_empty()).then(|| 0..self.preedit.encode_utf16().count())
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preedit.clear();
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        if self.plugins.popup.is_some() {
            if let Some(text) = item.text() {
                self.insert_live_text(&text, cx);
            }
            return;
        }
        self.paste_item(item, PasteKind::Normal, cx);
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.popup.is_some() {
            self.insert_live_text(text, cx);
            self.unmark_text(window, cx);
            return;
        }
        if self.restoring || self.confirm.is_some() {
            return;
        }
        if self.quick_target().is_some() {
            self.template_insert(text);
            self.unmark_text(window, cx);
            return;
        }
        if self.menu.is_some() {
            return;
        }
        if self.on_plugin_page() && self.commands.is_none() {
            self.market_insert(text);
        } else if self.commands.is_some() {
            self.command_insert(text);
        } else if let Some(draft) = &mut self.tree_edit {
            draft.line.insert(text, 80);
        } else if let Some(editor) = &mut self.editor {
            editor.insert(text);
        } else if let Some(find) = &mut self.find {
            find.insert(text);
        } else if !self.general_insert(text, cx)
            && !self.terminal_theme_insert(text, cx)
            && !self.status_input(text, cx)
            && !self.target_insert(text)
            && !self.preference_insert(text)
            && !self.pricing_insert(text)
            && !self.proxy_insert(text)
            && !self.history_source_insert(text)
            && !self.history_insert(text, cx)
            && !self.files_insert(text)
            && !self.template_insert(text)
            && !self.catalog_insert(text)
            && !self.git_insert(text)
            && !self.chat_insert(text, cx)
            && let Some(id) = self.active()
        {
            self.chat_yield(id);
            if let Some(session) = self.session(id) {
                session.input(text.as_bytes().to_vec());
            }
        }
        self.unmark_text(window, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.popup.is_some() && !self.editing_live_input() {
            return;
        }
        self.preedit = text.chars().filter(|c| !c.is_control()).collect();
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.cursor.or(Some(bounds))
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_mouse_side_buttons_switch_multiple_tabs() {
        let back = MouseButton::Navigate(NavigationDirection::Back);
        let forward = MouseButton::Navigate(NavigationDirection::Forward);
        assert_eq!(mouse_tab_back(back, 2), Some(true));
        assert_eq!(mouse_tab_back(forward, 3), Some(false));
        assert_eq!(mouse_tab_back(back, 1), None);
        assert_eq!(mouse_tab_back(forward, 0), None);
        assert_eq!(mouse_tab_back(MouseButton::Middle, 3), None);
    }

    #[test]
    fn ai_path_contains_only_the_relative_file_or_folder() {
        assert_eq!(ai_path(Path::new(""), true).as_deref(), Some("@"));
        assert_eq!(
            ai_path(Path::new(r"src\文件 a.rs"), false).as_deref(),
            Some("@src/文件 a.rs")
        );
        assert_eq!(
            ai_path(Path::new("src/gui"), true).as_deref(),
            Some("@src/gui/")
        );
        assert_eq!(ai_path(Path::new("../secret"), false), None);
        assert_eq!(ai_path(Path::new("/abs/path"), false), None);
    }
}
