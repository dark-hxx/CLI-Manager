//! Shared preference controls. Keep drafts out of persistent state until confirmation.
use super::Section;
use super::general::{MAX_COMPONENT_DOWNLOAD_TIMEOUT, MIN_COMPONENT_DOWNLOAD_TIMEOUT};
use super::integration::HookNumber;
use crate::{
    find::Line,
    model::Language,
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{
    Anchor, AnchoredPositionMode, Bounds, ClipboardItem, Context, Div, Keystroke, MouseButton,
    MouseDownEvent, ScrollStrategy, UniformListScrollHandle, anchored, canvas, deferred, div,
    point, prelude::*, px, rgb, size, uniform_list,
};

const WIDTH: f32 = 240.;
const TRACK: f32 = 156.;
const LANGUAGES: [&str; 3] = ["Auto / 自动", "简体中文", "English"];

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Language,
    Face(bool),
    Size(bool),
    Hook(HookNumber),
    HookPath(crate::model::Tool),
    DownloadTimeout,
    Color,
    Swatches(&'static str),
}

#[derive(Default)]
pub(crate) struct Controls {
    pub(super) system_light: bool,
    pub(super) storage: super::general::Storage,
    fonts: Option<Vec<String>>,
    variable_ui: bool,
    active: Option<Field>,
    draft: Line,
    highlight: usize,
    scroll: UniformListScrollHandle,
    drag: Option<(bool, u8)>,
    track_x: [f32; 2],
}
impl Controls {
    pub(crate) fn blur(&mut self) {
        self.active = None;
        self.drag = None;
        self.draft = Line::default();
        self.highlight = 0;
    }
    pub(super) fn set_fonts(&mut self, fonts: Vec<String>) {
        self.variable_ui = fonts.iter().any(|name| name == "Segoe UI Variable");
        self.fonts = Some(fonts);
    }
    pub(super) fn font_count(&self) -> Option<usize> {
        self.fonts.as_ref().map(Vec::len)
    }
    fn matches(&self) -> Vec<usize> {
        let query = self.draft.query.trim().to_lowercase();
        self.fonts
            .iter()
            .flatten()
            .enumerate()
            .filter(|(_, f)| query.is_empty() || f.to_lowercase().contains(&query))
            .map(|(i, _)| i)
            .collect()
    }
    pub(super) fn invalid_color(&self) -> bool {
        self.active == Some(Field::Color) && parse_color(&self.draft.query).is_err()
    }
}
fn parse_color(raw: &str) -> Result<Option<u32>, ()> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let hex = s.strip_prefix('#').ok_or(())?;
    if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(());
    }
    u32::from_str_radix(hex, 16).map(Some).map_err(|_| ())
}
fn size_range(mono: bool) -> (u8, u8) {
    if mono { (8, 32) } else { (11, 18) }
}
fn slider_size(mono: bool, dx: f32) -> u8 {
    let (lo, hi) = size_range(mono);
    lo + ((dx / TRACK).clamp(0., 1.) * f32::from(hi - lo)).round() as u8
}
impl Workspace {
    fn current_size(&self, mono: bool) -> u8 {
        if mono {
            self.prefs.font_size
        } else {
            self.prefs.appearance.general.size
        }
    }
    pub(crate) fn interface_font(&self) -> &str {
        let appearance = &self.prefs.appearance;
        if appearance.general.face.is_none()
            && appearance.ui_font() == "Segoe UI"
            && self.preferences.controls.variable_ui
        {
            "Segoe UI Variable"
        } else {
            appearance.ui_font()
        }
    }
    fn face(&self, mono: bool) -> &str {
        if mono {
            self.prefs.appearance.mono_font()
        } else {
            self.interface_font()
        }
    }
    fn language_index(&self) -> usize {
        if self.prefs.appearance.general.auto_language {
            0
        } else if self.lang() == Language::Chinese {
            1
        } else {
            2
        }
    }
    fn focus_control(&mut self, field: Field, cx: &mut Context<Self>) {
        self.preferences.dropdown = None;
        self.catalog.shell_choice = None;
        let mut draft = Line::default();
        let mut selected = 0;
        match field {
            Field::Language => selected = self.language_index(),
            Field::Face(mono) => {
                selected = self
                    .preferences
                    .controls
                    .fonts
                    .iter()
                    .flatten()
                    .position(|f| f == self.face(mono))
                    .unwrap_or_default();
            }
            Field::Size(mono) => draft = Line::from_text(self.current_size(mono).to_string()),
            Field::Hook(key) => {
                draft = Line::from_text(key.value(&self.prefs.appearance.notifications).to_string())
            }
            Field::DownloadTimeout => {
                self.proxy_panel.blur();
                draft = Line::from_text(
                    self.prefs
                        .appearance
                        .general
                        .component_download_timeout
                        .to_string(),
                );
            }
            Field::Color => {
                if let Some(c) = self.prefs.appearance.general.color {
                    draft = Line::from_text(format!("#{c:06x}"));
                }
            }
            Field::HookPath(_) | Field::Swatches(_) => {}
        }
        let controls = &mut self.preferences.controls;
        controls.active = Some(field);
        controls.draft = draft;
        controls.highlight = selected;
        controls.scroll = UniformListScrollHandle::new();
        if matches!(field, Field::Face(_)) {
            controls
                .scroll
                .scroll_to_item(selected, ScrollStrategy::Center);
        }
        cx.notify();
    }
    fn close_control(&mut self, cx: &mut Context<Self>) {
        self.preferences.controls.blur();
        self.preedit.clear();
        cx.notify();
    }
    fn set_font_size(&mut self, mono: bool, value: u8, cx: &mut Context<Self>) {
        let (lo, hi) = size_range(mono);
        let value = value.clamp(lo, hi);
        if value != self.current_size(mono) && self.provider_writable(cx) {
            if mono {
                self.prefs.font_size = value;
            } else {
                self.prefs.appearance.general.size = value;
                self.remeasure_chats();
            }
            self.save();
        }
        self.close_control(cx);
    }
    fn set_text_color(&mut self, color: Option<u32>, cx: &mut Context<Self>) {
        if self.provider_writable(cx) {
            self.prefs.appearance.general.color = color;
            self.save();
        }
        self.close_control(cx);
    }
    fn set_download_timeout(&mut self, secs: u16, cx: &mut Context<Self>) {
        let value = secs.clamp(
            MIN_COMPONENT_DOWNLOAD_TIMEOUT,
            MAX_COMPONENT_DOWNLOAD_TIMEOUT,
        );
        if value != self.prefs.appearance.general.component_download_timeout
            && self.provider_writable(cx)
        {
            self.prefs.appearance.general.component_download_timeout = value;
            self.save();
        }
        self.close_control(cx);
    }
    fn commit_control(&mut self, cx: &mut Context<Self>) {
        let c = &self.preferences.controls;
        match c.active {
            Some(Field::Language) => {
                let index = c.highlight;
                if self.provider_writable(cx) {
                    self.prefs.appearance.general.auto_language = index == 0;
                    self.prefs.lang = if index == 1 {
                        Language::Chinese
                    } else {
                        Language::English
                    };
                    self.resolve_appearance();
                    self.save();
                }
            }
            Some(Field::Face(mono)) => {
                let Some(&index) = c.matches().get(c.highlight) else {
                    return;
                };
                self.select_font(mono, index, cx);
                return;
            }
            Some(Field::Size(mono)) => {
                if let Ok(n) = c.draft.query.parse::<u8>() {
                    self.set_font_size(mono, n, cx);
                    return;
                }
            }
            Some(Field::Hook(key)) => {
                if let Ok(n) = c.draft.query.parse::<u16>()
                    && self.provider_writable(cx)
                {
                    key.set(&mut self.prefs.appearance.notifications, n);
                    if key == HookNumber::Seconds {
                        self.reset_hook_timers(cx);
                    }
                    self.save();
                }
            }
            Some(Field::HookPath(tool)) => {
                let path = c.draft.query.trim().to_owned();
                self.close_control(cx);
                if self.provider_writable(cx) {
                    if matches!(tool, crate::model::Tool::Claude | crate::model::Tool::Codex) {
                        self.set_primary_hook_path(tool, path, cx);
                    } else {
                        self.set_extra_hook_path(tool, path, cx);
                    }
                }
                return;
            }
            Some(Field::DownloadTimeout) => {
                if let Ok(n) = c.draft.query.trim().parse::<u16>() {
                    self.set_download_timeout(n, cx);
                    return;
                }
            }
            Some(Field::Color) => {
                if let Ok(color) = parse_color(&c.draft.query) {
                    self.set_text_color(color, cx);
                    return;
                }
                // Keep the inline error visible without covering the field with a toast.
                cx.notify();
                return;
            }
            _ => {}
        }
        self.close_control(cx);
    }
    fn select_font(&mut self, mono: bool, index: usize, cx: &mut Context<Self>) {
        if let Some(font) = self
            .preferences
            .controls
            .fonts
            .as_ref()
            .and_then(|v| v.get(index))
            .cloned()
            && self.provider_writable(cx)
        {
            let g = &mut self.prefs.appearance.general;
            if mono {
                g.mono_face = Some(font);
            } else {
                g.face = Some(font);
            }
            self.remeasure_chats();
            self.save();
        }
        self.close_control(cx);
    }
    fn control_active(&self) -> bool {
        self.page == Page::Settings
            && match self.preferences.controls.active {
                Some(Field::Hook(_) | Field::HookPath(_)) => self.section == Section::Hooks,
                Some(Field::DownloadTimeout) => self.section == Section::Proxy,
                Some(_) => matches!(self.section, Section::General | Section::Terminal),
                None => false,
            }
    }
    pub(crate) fn general_insert(&mut self, input: &str, cx: &mut Context<Self>) -> bool {
        if !self.control_active() {
            return false;
        }
        let c = &mut self.preferences.controls;
        match c.active {
            Some(Field::Face(_)) => {
                c.draft.insert(input, 80);
                c.highlight = 0;
                c.scroll.scroll_to_item(0, ScrollStrategy::Nearest);
            }
            Some(Field::Size(_)) if input.bytes().all(|x| x.is_ascii_digit()) => {
                c.draft.insert(input, 3)
            }
            Some(Field::Hook(_)) if input.bytes().all(|x| x.is_ascii_digit()) => {
                c.draft.insert(input, 4)
            }
            Some(Field::DownloadTimeout) if input.bytes().all(|x| x.is_ascii_digit()) => {
                c.draft.insert(input, 4)
            }
            Some(Field::HookPath(_)) => c.draft.insert(input, 4096),
            Some(Field::Color) => c.draft.insert(input, 16),
            _ => {}
        }
        cx.notify();
        true
    }
    pub(crate) fn general_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.control_active() {
            return false;
        }
        let name = key.key.as_str();
        let c = &mut self.preferences.controls;
        match name {
            "escape" => self.close_control(cx),
            "tab" | "enter" => self.commit_control(cx),
            "v" if key.modifiers.control => self.paste(cx),
            "a" if key.modifiers.control => c.draft.select_all(),
            "c" if key.modifiers.control && c.draft.selected() => {
                let range = c.draft.selection();
                cx.write_to_clipboard(ClipboardItem::new_string(c.draft.query[range].to_owned()));
            }
            "home" | "end" if c.active == Some(Field::Language) => {
                c.highlight = if name == "home" {
                    0
                } else {
                    LANGUAGES.len() - 1
                };
            }
            "up" | "down" => {
                if let Some(Field::Hook(key)) = c.active {
                    let n = c.draft.query.parse::<u16>().unwrap_or_default();
                    let next = if name == "up" {
                        n.saturating_add(1)
                    } else {
                        n.saturating_sub(1)
                    };
                    c.draft = Line::from_text(key.clamp(next).to_string());
                } else if let Some(Field::DownloadTimeout) = c.active {
                    let n = c
                        .draft
                        .query
                        .parse::<u16>()
                        .unwrap_or(self.prefs.appearance.general.component_download_timeout);
                    let next = if name == "up" {
                        n.saturating_add(30)
                    } else {
                        n.saturating_sub(30)
                    };
                    c.draft = Line::from_text(
                        next.clamp(
                            MIN_COMPONENT_DOWNLOAD_TIMEOUT,
                            MAX_COMPONENT_DOWNLOAD_TIMEOUT,
                        )
                        .to_string(),
                    );
                } else if let Some(Field::Size(mono)) = c.active {
                    let v = c.draft.query.parse::<u8>().unwrap_or(13);
                    let (lo, hi) = size_range(mono);
                    let next = if name == "up" {
                        v.saturating_add(1)
                    } else {
                        v.saturating_sub(1)
                    };
                    c.draft = Line::from_text(next.clamp(lo, hi).to_string());
                } else {
                    let n = if c.active == Some(Field::Language) {
                        LANGUAGES.len()
                    } else {
                        c.matches().len()
                    };
                    if n > 0 {
                        c.highlight = (c.highlight + if name == "up" { n - 1 } else { 1 }) % n;
                        c.scroll
                            .scroll_to_item(c.highlight, ScrollStrategy::Nearest);
                    }
                }
            }
            "left" | "right" | "home" | "end" | "backspace" | "delete" => {
                c.draft.edit(name);
                if matches!(name, "backspace" | "delete") {
                    c.highlight = 0;
                    c.scroll.scroll_to_item(0, ScrollStrategy::Nearest);
                }
            }
            _ => return key.modifiers.control || key.modifiers.alt,
        }
        cx.notify();
        true
    }
    fn pref_popup(&self, field: Field, p: Theme, cx: &Context<Self>) -> gpui::Stateful<Div> {
        p.floating_menu("preference-popup")
            .w(px(WIDTH))
            .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                if ui.preferences.controls.active == Some(field) {
                    ui.close_control(cx);
                }
            }))
    }
    fn selector(
        &self,
        id: &'static str,
        field: Field,
        caption: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let open = self.preferences.controls.active == Some(field);
        let trigger = p
            .button(id, "")
            .w_full()
            .h(px(32.))
            .rounded(px(7.))
            .bg(rgb(p.panel))
            .border_color(rgb(p.line))
            .justify_between()
            .child(text(caption, 13., p.text).min_w_0().flex_1().truncate())
            .child(icon("ChevronsUpDown", 13., p.muted))
            .when(open, |el| el.border_color(rgb(p.accent)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, _: &MouseDownEvent, _, cx| {
                    if open {
                        ui.close_control(cx);
                    } else {
                        ui.focus_control(field, cx);
                    }
                }),
            );
        col().relative().w(px(WIDTH)).flex_none().child(trigger)
    }
    pub(super) fn language_dropdown(&self, p: Theme, cx: &Context<Self>) -> Div {
        let i = self.language_index();
        let field = Field::Language;
        let selector = self.selector("language-choice", field, LANGUAGES[i], p, cx);
        if self.preferences.controls.active != Some(field) {
            return selector;
        }
        let menu = self
            .pref_popup(field, p, cx)
            .children(LANGUAGES.iter().enumerate().map(|(n, name)| {
                p.button(("locale", n), name)
                    .justify_between()
                    .h(px(32.))
                    .rounded_md()
                    .bg(rgb(p.panel))
                    .border_0()
                    .when(self.preferences.controls.highlight == n, |el| {
                        el.bg(rgb(p.active))
                    })
                    .when(n == i, |el| el.child(icon(CHECK, 14., p.accent)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.preferences.controls.highlight = n;
                        ui.commit_control(cx);
                    }))
            }));
        selector.child(floating(menu))
    }
    pub(super) fn font_dropdown(&self, mono: bool, p: Theme, cx: &Context<Self>) -> Div {
        let field = Field::Face(mono);
        let label = match self.face(mono) {
            ".SystemUIFont" => self.t("系统字体", "System font"),
            name => name,
        };
        let selector = self.selector(
            if mono { "term-face" } else { "app-face" },
            field,
            label,
            p,
            cx,
        );
        let c = &self.preferences.controls;
        if c.active != Some(field) {
            return selector;
        }
        let mut menu = self.pref_popup(field, p, cx).gap(px(5.)).child(
            row().flex_none().child(self.line_field(
                &c.draft,
                self.t("搜索系统字体", "Search fonts"),
                p,
                cx,
            )),
        );
        let matches = c.matches();
        let matches_count = matches.len();
        if matches.is_empty() {
            menu = menu.child(
                text(
                    self.t("未找到匹配的字体", "No matching fonts"),
                    13.,
                    p.muted,
                )
                .p(px(10.)),
            );
        } else {
            menu = menu.child(
                uniform_list(
                    "font-list",
                    matches.len(),
                    cx.processor(move |ui, range: std::ops::Range<usize>, _, cx| {
                        let state = &ui.preferences.controls;
                        range
                            .filter_map(|n| {
                                let index = *matches.get(n)?;
                                let name = state.fonts.as_ref()?.get(index)?;
                                Some(
                                    row()
                                        .id(("font-row", index))
                                        .h(px(29.))
                                        .px(px(6.))
                                        .rounded_md()
                                        .cursor_pointer()
                                        .when(state.highlight == n, |el| el.bg(rgb(p.active)))
                                        .hover(move |s| s.bg(rgb(p.hover)))
                                        .child(
                                            text(name, 13., p.text).min_w_0().flex_1().truncate(),
                                        )
                                        .when(ui.face(mono) == name, |el| {
                                            el.child(icon(CHECK, 14., p.accent))
                                        })
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            ui.select_font(mono, index, cx)
                                        })),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .h(px(29. * matches_count.min(7) as f32))
                .track_scroll(&c.scroll),
            );
        }
        selector.child(floating(menu))
    }

    pub(crate) fn slider_move(&mut self, x: f32, cx: &mut Context<Self>) {
        self.scrollback_drag(x, cx);
        let state = &mut self.preferences.controls;
        if let Some((mono, ref mut value)) = state.drag {
            let next = slider_size(mono, x - state.track_x[mono as usize]);
            if *value != next {
                *value = next;
                cx.notify();
            }
        }
    }
    pub(crate) fn slider_end(&mut self, cx: &mut Context<Self>) {
        self.scrollback_release(cx);
        if let Some((mono, size)) = self.preferences.controls.drag.take() {
            self.set_font_size(mono, size, cx);
        }
    }
    pub(super) fn font_size_control(&self, mono: bool, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.preferences.controls;
        let value = state
            .drag
            .filter(|(m, _)| *m == mono)
            .map_or_else(|| self.current_size(mono), |(_, v)| v);
        let (lo, hi) = size_range(mono);
        let pos = TRACK * f32::from(value - lo) / f32::from(hi - lo);
        let entity = cx.entity();
        let track = row()
            .id("size-track")
            .relative()
            .w(px(TRACK))
            .h(px(32.))
            .cursor_pointer()
            .child(
                canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |ui, _| {
                            ui.preferences.controls.track_x[mono as usize] = bounds.origin.x.into()
                        })
                    },
                    |_, _, _, _| (),
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .h(px(8.))
                    .w_full()
                    .rounded_full()
                    .bg(rgb(p.line))
                    .child(div().h_full().w(px(pos)).rounded_full().bg(rgb(p.primary))),
            )
            .child(
                div()
                    .absolute()
                    .left(px(pos - 8.))
                    .size(px(16.))
                    .rounded_full()
                    .bg(rgb(p.primary))
                    .border_color(rgb(0xffffff))
                    .border_4(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                    ui.preferences.controls.drag = Some((mono, value));
                    ui.slider_move(e.position.x.into(), cx);
                    cx.stop_propagation();
                }),
            );
        let field = Field::Size(mono);
        let number = if state.active == Some(field) {
            row()
                .w(px(48.))
                .child(self.line_field(&state.draft, "", p, cx))
                .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                    if ui.preferences.controls.active == Some(field) {
                        ui.commit_control(cx);
                    }
                }))
        } else {
            row().w(px(48.)).child(
                p.button("edit-size", "")
                    .w_full()
                    .border_0()
                    .bg(rgb(p.bg))
                    .child(value.to_string())
                    .on_click(cx.listener(move |ui, _, _, cx| ui.focus_control(field, cx))),
            )
        };
        let step = |plus| {
            row()
                .id(("step-size", plus as usize))
                .size(px(16.))
                .cursor_pointer()
                .justify_center()
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(icon(if plus { "ChevronUp" } else { DOWN }, 11., p.sub))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.set_font_size(mono, if plus { value + 1 } else { value - 1 }, cx)
                }))
        };
        row()
            .flex_none()
            .w(px(WIDTH))
            .justify_between()
            .child(track)
            .child(
                row()
                    .bg(rgb(p.bg))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(number)
                    .child(col().child(step(true)).child(step(false))),
            )
    }
    pub(crate) fn hook_path_input(
        &self,
        tool: crate::model::Tool,
        current: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let field = Field::HookPath(tool);
        let hint = self.t(
            "输入配置目录，回车保存",
            "Enter a configuration directory and press Enter",
        );
        let control = row().flex_1().min_w_0();
        if self.preferences.controls.active == Some(field) {
            control.child(
                row()
                    .id((
                        "hook-path-active",
                        crate::model::Tool::CLIS
                            .iter()
                            .position(|t| *t == tool)
                            .unwrap_or_default(),
                    ))
                    .flex_1()
                    .min_w_0()
                    .child(self.line_field(&self.preferences.controls.draft, hint, p, cx))
                    .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                        if ui.preferences.controls.active == Some(field) {
                            ui.commit_control(cx);
                        }
                    })),
            )
        } else {
            let path = current.to_owned();
            control.child(
                row()
                    .id((
                        "hook-path",
                        crate::model::Tool::CLIS
                            .iter()
                            .position(|t| *t == tool)
                            .unwrap_or_default(),
                    ))
                    .flex_1()
                    .min_w_0()
                    .h(px(31.))
                    .bg(rgb(p.bg))
                    .px(px(10.))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(p.line))
                    .cursor_text()
                    .tooltip(p.tip(if path.is_empty() {
                        hint.to_owned()
                    } else {
                        path.clone()
                    }))
                    .child(
                        text(
                            if path.is_empty() { hint } else { current },
                            12.,
                            if path.is_empty() { p.muted } else { p.text },
                        )
                        .truncate(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                            ui.hook_editor.close();
                            ui.focus_control(field, cx);
                            let c = &mut ui.preferences.controls;
                            c.draft = Line::from_text(path.clone());
                            c.draft.press(e.position);
                        }),
                    ),
            )
        }
    }

    pub(super) fn hook_number(
        &self,
        key: HookNumber,
        enabled: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let field = Field::Hook(key);
        let value = key.value(&self.prefs.appearance.notifications);
        let state = &self.preferences.controls;
        let active = state.active == Some(field);
        let stepper = col().flex_none().children([true, false].map(|up| {
            let glyph = if up { "ChevronUp" } else { DOWN };
            row()
                .id(("hook-step", key as usize * 2 + usize::from(up)))
                .w(px(19.))
                .h(px(15.))
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(icon(glyph, 12., p.sub))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if !ui.provider_writable(cx) {
                        return;
                    }
                    let n = &mut ui.prefs.appearance.notifications;
                    let v = key.value(n);
                    key.set(
                        n,
                        if up {
                            v.saturating_add(1)
                        } else {
                            v.saturating_sub(1)
                        },
                    );
                    if key == HookNumber::Seconds {
                        ui.reset_hook_timers(cx);
                    }
                    ui.save();
                    cx.notify();
                }))
        }));
        let control = row().flex_none().gap(px(2.)).w(px(95.)).justify_center();
        if !enabled {
            return control.h(px(32.)).rounded_md().bg(rgb(p.bg)).child(text(
                value.to_string(),
                13.,
                p.muted,
            ));
        }
        if active {
            control
                .child(self.line_field(&state.draft, "", p, cx))
                .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                    if ui.preferences.controls.active == Some(field) {
                        ui.commit_control(cx);
                    }
                }))
        } else {
            control
                .child(
                    p.button(("edit-hook-value", key as usize), "")
                        .flex_1()
                        .bg(rgb(p.bg))
                        .child(value.to_string())
                        .on_click(cx.listener(move |ui, _, _, cx| ui.focus_control(field, cx))),
                )
                .child(stepper)
        }
    }
    pub(crate) fn download_timeout_control(&self, p: Theme, cx: &Context<Self>) -> Div {
        let field = Field::DownloadTimeout;
        let value = self.prefs.appearance.general.component_download_timeout;
        let state = &self.preferences.controls;
        let active = state.active == Some(field);
        let presets: [(u16, &str); 4] = [
            (180, self.t("3 分钟", "3 min")),
            (300, self.t("5 分钟", "5 min")),
            (600, self.t("10 分钟", "10 min")),
            (1800, self.t("30 分钟", "30 min")),
        ];
        let pills = p.segmented().children(presets.into_iter().map(|(secs, label)| {
            p.segment(("download-timeout-preset", secs as usize), label, value == secs)
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.proxy_panel.blur();
                    ui.set_download_timeout(secs, cx);
                }))
        }));
        let stepper = col().flex_none().children([true, false].map(|up| {
            let glyph = if up { "ChevronUp" } else { DOWN };
            row()
                .id(("download-timeout-step", usize::from(up)))
                .w(px(19.))
                .h(px(15.))
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(icon(glyph, 12., p.sub))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.proxy_panel.blur();
                    let cur = ui.prefs.appearance.general.component_download_timeout;
                    let next = if up {
                        cur.saturating_add(30)
                    } else {
                        cur.saturating_sub(30)
                    };
                    ui.set_download_timeout(next, cx);
                }))
        }));
        let editor = if active {
            row()
                .w(px(86.))
                .child(self.line_field(&state.draft, "60-3600", p, cx))
                .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                    if ui.preferences.controls.active == Some(field) {
                        ui.commit_control(cx);
                    }
                }))
        } else {
            row()
                .flex_none()
                .gap(px(2.))
                .w(px(96.))
                .child(
                    p.button("edit-download-timeout", "")
                        .flex_1()
                        .bg(rgb(p.bg))
                        .border_color(rgb(p.line))
                        .child(value.to_string())
                        .on_click(cx.listener(move |ui, _, _, cx| ui.focus_control(field, cx))),
                )
                .child(stepper)
        };
        row()
            .flex_wrap()
            .gap(px(10.))
            .child(pills)
            .child(
                row()
                    .flex_none()
                    .gap(px(6.))
                    .child(editor)
                    .child(text(self.t("秒", "s"), 12., p.sub)),
            )
    }

    pub(super) fn color_swatch(
        &self,
        id: &'static str,
        color: u32,
        p: Theme,
        cx: &Context<Self>,
        change: impl Fn(&mut Self, u32, &mut Context<Self>) + 'static + Copy,
    ) -> Div {
        let field = Field::Swatches(id);
        let open = self.preferences.controls.active == Some(field);
        let swatch = p
            .button(id, "")
            .size(px(32.))
            .p(px(4.))
            .child(div().size(px(24.)).rounded_md().bg(rgb(color)))
            .tooltip(p.tip(format!("#{color:06X}")))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, _: &MouseDownEvent, _, cx| {
                    if open {
                        ui.close_control(cx)
                    } else {
                        ui.focus_control(field, cx)
                    }
                }),
            );
        let mut wrap = col().relative().child(swatch);
        if open {
            let colors = [
                0xf6f5f2, 0xe6dfdb, 0xd9e9ff, 0xbcddd6, 0xf8d9b4, 0xf5bdca, 0xd7c5ff, 0x222324,
                0x364152, 0x285eb8, 0x225a4c, 0x80401a, 0x7b2c3f, 0x60368b,
            ];
            let menu = self
                .pref_popup(field, p, cx)
                .child(
                    row()
                        .flex_wrap()
                        .gap(px(4.))
                        .children(colors.into_iter().map(|v| {
                            div()
                                .id(("font-swatch", v as usize))
                                .size(px(28.))
                                .border_1()
                                .border_color(rgb(p.line))
                                .rounded_md()
                                .bg(rgb(v))
                                .cursor_pointer()
                                .hover(move |s| s.border_color(rgb(p.accent)))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.close_control(cx);
                                    change(ui, v, cx);
                                }))
                        })),
                );
            wrap = wrap.child(floating(menu));
        }
        wrap
    }

    pub(super) fn text_color_field(&self, default: u32, p: Theme, cx: &Context<Self>) -> Div {
        let c = &self.preferences.controls;
        let value = self.prefs.appearance.general.color.unwrap_or(default);
        let wrap = self.color_swatch("text-swatches", value, p, cx, |ui, v, cx| {
            ui.set_text_color(Some(v), cx);
        });
        let mut field = row().w(px(116.));
        if c.active == Some(Field::Color) {
            field = field
                .child(self.line_field(&c.draft, "#RRGGBB", p, cx))
                .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                    if ui.preferences.controls.active == Some(Field::Color) {
                        if ui.preferences.controls.invalid_color() {
                            ui.close_control(cx);
                        } else {
                            ui.commit_control(cx);
                        }
                    }
                }));
        } else {
            field = field.child(
                p.button("edit-color", "")
                    .justify_start()
                    .w_full()
                    .bg(rgb(p.bg))
                    .child(text(
                        format!(
                            "#{:06x}",
                            self.prefs.appearance.general.color.unwrap_or(default)
                        ),
                        13.,
                        p.sub,
                    ))
                    .on_click(cx.listener(|ui, _, _, cx| ui.focus_control(Field::Color, cx))),
            );
        }
        row().flex_none().gap(px(8.)).child(wrap).child(field).when(
            self.prefs.appearance.general.color.is_some(),
            |el| {
                el.child(
                    p.button("color-reset", self.t("重置", "Reset"))
                        .on_click(cx.listener(|ui, _, _, cx| ui.set_text_color(None, cx))),
                )
            },
        )
    }
}

pub(super) fn floating(menu: gpui::Stateful<Div>) -> Div {
    div().absolute().left_0().top_0().child(
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Local)
                .attach(
                    Bounds::new(Default::default(), size(px(WIDTH), px(32.))),
                    Anchor::BottomLeft,
                )
                .offset(point(px(0.), px(4.)))
                .snap_to_window_with_margin(px(8.))
                .child(menu),
        )
        .with_priority(4),
    )
}

#[test]
fn color_edits_and_slider_ranges() {
    assert_eq!(parse_color("#0aB3f9"), Ok(Some(0xab3f9)));
    assert_eq!(parse_color(" "), Ok(None));
    for value in ["#1234", "ffaa33", "#rr0011", "#11223344"] {
        assert!(parse_color(value).is_err());
    }
    for (mono, lo, hi) in [(true, 8, 32), (false, 11, 18)] {
        assert_eq!(slider_size(mono, -100.), lo);
        assert_eq!(slider_size(mono, TRACK * 2.), hi);
    }
}
