//! Declarative controls. Drafts are owned by this popup, never by a terminal.
use super::{Control, Pick, Popup, Row, Workspace};
use crate::{
    find::Line,
    plugins::services::{Live, PanelAction},
    style::*,
};
use gpui::{Context, KeyDownEvent, Task, prelude::*, px, rgb};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(super) struct State {
    pub(super) bound_projects: Vec<u64>,
    pub(super) busy: bool,
    pub(super) has_fields: bool,
    pub(super) editor: Option<(usize, Line)>,
    pub(super) picking: bool,
    poll: Option<String>,
    expires: Option<u64>,
    timer: Option<Task<()>>,
}

fn seconds_left(end: u64, now: u64) -> u64 {
    end.saturating_sub(now).div_ceil(1000)
}

impl State {
    pub(super) fn remaining(&self) -> Option<u64> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis() as u64;
        self.expires.map(|end| seconds_left(end, now))
    }
}

impl Popup {
    pub(super) fn add_controls(&mut self, live: Live) {
        self.live.bound_projects = live.bound_projects;
        self.live.busy = live.busy;
        self.live.poll = live.poll;
        self.live.expires = live.expires_at;
        self.live.has_fields = !live.controls.is_empty();
        let controls = live.controls.into_iter().map(|field| Row {
            pick: Pick::Field(field),
            label: String::new(),
            glyph: "",
        });
        self.rows.splice(0..0, controls);
        self.skip_headers(false);
    }

    pub(super) fn skip_headers(&mut self, reverse: bool) {
        let n = self.rows.len();
        // The host always supplies a final close row.
        while matches!(
            self.rows[self.cursor].pick,
            Pick::Field(Control::Section { .. })
        ) {
            self.cursor = (self.cursor + if reverse { n - 1 } else { 1 }) % n;
        }
    }

    fn dropdown(&self) -> Option<usize> {
        self.rows
            .iter()
            .position(|r| matches!(r.pick, Pick::Option { .. } | Pick::MenuItem(_)))
            .map(|i| i.saturating_sub(1))
    }

    pub(super) fn dismiss_dropdown(&mut self) -> bool {
        if let Some(i) = self.dropdown() {
            self.rows
                .retain(|r| !matches!(r.pick, Pick::Option { .. } | Pick::MenuItem(_)));
            self.cursor = i;
            return true;
        }
        false
    }

    pub(super) fn collapse_fields(&mut self) -> bool {
        self.dismiss_dropdown() || self.live.editor.take().is_some()
    }

    fn dropdown_anchor(&mut self, index: usize) -> Option<usize> {
        let old = self.dropdown();
        let index = index
            - self
                .rows
                .iter()
                .take(index)
                .filter(|r| matches!(r.pick, Pick::Option { .. } | Pick::MenuItem(_)))
                .count();
        self.collapse_fields();
        (old != Some(index)).then_some(index)
    }

    pub(super) fn toggle_more(&mut self, index: usize) {
        let Some(index) = self.dropdown_anchor(index) else {
            return;
        };
        let Pick::More(actions) = &self.rows[index].pick else {
            return;
        };
        let entries: Vec<_> = actions
            .iter()
            .map(|a| Row {
                pick: Pick::MenuItem(a.clone()),
                label: a.label.clone(),
                glyph: "",
            })
            .collect();
        self.rows.splice(index + 1..index + 1, entries);
        self.cursor = index + 1;
        self.reveal_cursor();
    }

    fn toggle_choice(&mut self, index: usize) {
        let Some(index) = self.dropdown_anchor(index) else {
            return;
        };
        let Pick::Field(Control::Choice {
            id,
            selected,
            options,
            ..
        }) = &self.rows[index].pick
        else {
            return;
        };
        let selected_index = options
            .iter()
            .position(|o| o.value == *selected)
            .unwrap_or(0);
        let rows: Vec<_> = options
            .iter()
            .map(|o| Row {
                pick: Pick::Option {
                    id: id.clone(),
                    value: o.value.clone(),
                },
                label: o.detail.as_ref().map_or_else(
                    || o.label.clone(),
                    |detail| format!("{}   ·   {detail}", o.label),
                ),
                glyph: if *selected == o.value { CHECK } else { "" },
            })
            .collect();
        self.rows.splice(index + 1..index + 1, rows);
        self.cursor = index + 1 + selected_index;
        self.reveal_cursor();
    }
}

impl Workspace {
    pub(super) fn start_panel_timer(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.plugins.popup else {
            return;
        };
        if p.live.poll.is_none() && p.live.expires.is_none() {
            return;
        }
        let start = Instant::now();
        // The task is dropped with its popup. Do not refresh over input,
        // confirmations or a different project. Never read the clipboard here.
        p.live.timer = Some(cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let again = weak.update(cx, |ui, cx| {
                    let Some(p) = ui.plugins.popup.as_ref() else {
                        return false;
                    };
                    if p.project != ui.project_id() || !ui.workspace_writable() {
                        return false;
                    }
                    let remaining = p.live.remaining();
                    if remaining.is_some() {
                        cx.notify();
                    }
                    if ui.plugins.busy
                        || p.live.picking
                        || p.live.editor.is_some()
                        || p.dropdown().is_some()
                    {
                        return true;
                    }
                    let Some(id) = p.live.poll.clone() else {
                        return remaining != Some(0);
                    };
                    if remaining != Some(0) && start.elapsed() < Duration::from_secs(2) {
                        return true;
                    }
                    if !ui
                        .plugins
                        .items
                        .iter()
                        .any(|it| p.matches(it) && it.active())
                    {
                        return false;
                    }
                    ui.invoke_panel_action(p.owner.0.clone(), p.owner.1.clone(), id, None, cx);
                    false
                });
                if !matches!(again, Ok(true)) {
                    break;
                }
            }
        }));
    }

    pub(super) fn pick_live_control(
        &mut self,
        mut popup: Popup,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Pick::Field(control) = &popup.rows[index].pick else {
            return;
        };
        match control {
            Control::Section { .. } => {}
            Control::Toggle { id, label, .. } => {
                let action = PanelAction {
                    id: id.clone(),
                    label: label.clone(),
                    confirm: false,
                    paste: false,
                };
                let owner = popup.owner.clone();
                if popup.dashboard.is_some() {
                    popup.collapse_fields();
                    self.plugins.popup = Some(popup);
                }
                self.pick_panel_action(owner, action, None, cx);
                return;
            }
            Control::Choice { .. } => popup.toggle_choice(index),
            Control::Path { .. } => {
                self.choose_panel_path(popup, index, cx);
                return;
            }
            Control::Input { id, .. } => {
                if let Some((i, line)) = &popup.live.editor
                    && *i == index
                {
                    if !line.query.trim().is_empty() && self.preedit.is_empty() {
                        let owner = popup.owner.clone();
                        let id = id.clone();
                        let text = line.query.clone();
                        popup.collapse_fields();
                        self.preedit.clear();
                        self.plugins.popup = Some(popup);
                        self.invoke_panel_action(owner.0, owner.1, id, Some(text), cx);
                        return;
                    }
                } else {
                    let i = index
                        - popup
                            .rows
                            .iter()
                            .take(index)
                            .filter(|r| matches!(r.pick, Pick::Option { .. } | Pick::MenuItem(_)))
                            .count();
                    popup.collapse_fields();
                    popup.cursor = i;
                    popup.live.editor = Some((i, Line::default()));
                    popup.reveal_cursor();
                }
            }
        }
        self.preedit.clear();
        self.plugins.popup = Some(popup);
    }

    pub(crate) fn editing_live_input(&self) -> bool {
        self.plugins
            .popup
            .as_ref()
            .is_some_and(|p| p.live.editor.is_some())
    }

    pub(crate) fn insert_live_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let project_space = text == " "
            && self
                .plugins
                .popup
                .as_ref()
                .is_some_and(Popup::is_project_picker);
        if let Some((_, line)) = self
            .plugins
            .popup
            .as_mut()
            .and_then(|p| p.live.editor.as_mut())
            && (project_space || crate::plugins::contributions::label(text, 4096))
        {
            line.insert(text, 1024);
            cx.notify();
        }
    }

    pub(crate) fn live_input_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some((_, line)) = self
            .plugins
            .popup
            .as_mut()
            .and_then(|p| p.live.editor.as_mut())
        else {
            return false;
        };
        let k = &event.keystroke;
        let key = k.key.as_str();
        if !self.preedit.is_empty() {
            return true;
        }
        if k.modifiers.control || k.modifiers.platform {
            match key {
                "a" => line.select_all(),
                "v" if !event.is_held => {
                    if let Some(value) = cx.read_from_clipboard().and_then(|it| it.text()) {
                        self.insert_live_text(&value, cx);
                    }
                }
                "c" | "x" if line.selected() => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                        line.selected_text().to_owned(),
                    ));
                    if key == "x" {
                        line.edit("delete");
                    }
                }
                _ => {}
            }
        } else {
            match key {
                "escape" | "enter" | "tab" => return false,
                _ => line.edit(key),
            }
        }
        cx.notify();
        true
    }

    pub(super) fn live_field(
        &self,
        model: &Popup,
        i: usize,
        field: &Control,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let current = model.keyboard_nav && i == model.cursor;
        let clickable = row()
            .id(("plugin-control", i))
            .flex_none()
            .mx(px(if model.dashboard.is_some() { 0. } else { 8. }))
            .px(px(if model.dashboard.is_some() { 4. } else { 10. }))
            .gap(px(10.))
            .h(px(40.))
            .rounded(px(7.))
            .cursor_pointer()
            .when(current && model.dashboard.is_none(), |d| {
                d.bg(rgb(p.active))
            })
            .when(
                current
                    && model.dashboard.is_some()
                    && !matches!(field, Control::Choice { .. } | Control::Input { .. }),
                |d| d.border_1().border_color(rgb(p.accent)),
            )
            .hover(move |d| d.bg(rgb(p.hover)))
            .on_click(cx.listener(move |ui, _, _, cx| {
                cx.stop_propagation();
                ui.click_plugin_row(i, cx);
            }));
        let title = |label: &str| text(label, 13., p.text).min_w_0().truncate();
        match field {
            Control::Section { label } => row()
                .flex_none()
                .h(px(31.))
                .px(px(18.))
                .child(
                    text(label, 12., p.accent)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .truncate(),
                )
                .into_any_element(),
            Control::Toggle { label, on, .. } => clickable
                .child(title(label))
                .child(row().flex_1())
                .child(self.switch_view(("plugin-live-switch", i), *on, p))
                .into_any_element(),
            Control::Choice {
                label,
                selected,
                options,
                ..
            } => {
                let open = model
                    .rows
                    .get(i + 1)
                    .is_some_and(|r| matches!(r.pick, Pick::Option { .. }));
                let value = options
                    .iter()
                    .find(|o| o.value == *selected)
                    .map(|o| o.label.clone())
                    .unwrap_or_default();
                clickable
                    .child(title(label))
                    .child(row().flex_1())
                    .child(
                        row()
                            .min_w_0()
                            .max_w(px(290.))
                            .h(px(32.))
                            .rounded(px(7.))
                            .bg(rgb(p.bg))
                            .border_1()
                            .border_color(rgb(if open || (current && model.dashboard.is_some()) {
                                p.accent
                            } else {
                                p.line
                            }))
                            .px(px(10.))
                            .gap(px(6.))
                            .child(text(&value, 12.5, p.text).truncate().min_w_0())
                            .child(icon(
                                if open { "ChevronUp" } else { DOWN },
                                13.,
                                if open { p.accent } else { p.sub },
                            )),
                    )
                    .when(model.dropdown().is_none(), |d| d.tooltip(p.tip(value)))
                    .into_any_element()
            }
            Control::Path {
                label,
                directory,
                extension,
                ..
            } => {
                let browse = if *directory {
                    self.t("选择文件夹…", "Choose folder…").to_string()
                } else if extension.is_empty() {
                    self.t("选择文件…", "Choose file…").to_string()
                } else {
                    format!("{} .{}…", self.t("选择", "Choose"), extension)
                };
                clickable
                    .child(title(label))
                    .child(row().flex_1())
                    .child(
                        row()
                            .flex_none()
                            .h(px(28.))
                            .px(px(10.))
                            .gap(px(5.))
                            .rounded(px(7.))
                            .bg(rgb(p.raised))
                            .border_1()
                            .border_color(rgb(p.line))
                            .child(icon(FOLDER, 13., p.accent))
                            .child(text(browse, 12., p.text)),
                    )
                    .into_any_element()
            }
            Control::Input {
                label, placeholder, ..
            } => {
                let mx = if model.dashboard.is_some() { 0. } else { 10. };
                let field_label = text(label, 12., p.sub)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .truncate();
                if let Some((_, line)) = model.live.editor.as_ref().filter(|(index, _)| *index == i)
                {
                    return col()
                        .flex_none()
                        .w_full()
                        .px(px(mx))
                        .py(px(3.))
                        .gap(px(5.))
                        .child(field_label)
                        .child(
                            row()
                                .flex_none()
                                .w_full()
                                .gap(px(6.))
                                .child(self.line_field(line, placeholder, p, cx))
                                .child(
                                    p.primary(("plugin-submit", i))
                                        .h(px(32.))
                                        .px(px(12.))
                                        .rounded(px(7.))
                                        .child(self.t("确定", "OK"))
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            cx.stop_propagation();
                                            ui.click_plugin_row(i, cx);
                                        })),
                                )
                                .child(
                                    p.button(("plugin-cancel-edit", i), self.t("取消", "Cancel"))
                                        .h(px(32.))
                                        .px(px(10.))
                                        .rounded(px(7.))
                                        .border_color(rgb(p.line))
                                        .on_click(cx.listener(|ui, _, _, cx| {
                                            cx.stop_propagation();
                                            if let Some(popup) = &mut ui.plugins.popup {
                                                popup.live.editor = None;
                                            }
                                            ui.preedit.clear();
                                            cx.notify();
                                        })),
                                ),
                        )
                        .into_any_element();
                }
                col()
                    .flex_none()
                    .w_full()
                    .px(px(mx))
                    .py(px(3.))
                    .gap(px(5.))
                    .child(field_label)
                    .child(
                        row()
                            .id(("plugin-control", i))
                            .flex_none()
                            .w_full()
                            .h(px(32.))
                            .px(px(10.))
                            .rounded(px(7.))
                            .bg(rgb(p.bg))
                            .border_1()
                            .border_color(rgb(if current { p.accent } else { p.line }))
                            .cursor_text()
                            .hover(move |d| d.border_color(rgb(p.muted)))
                            .child(text(placeholder, 12.5, p.muted).min_w_0().truncate())
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.click_plugin_row(i, cx);
                            })),
                    )
                    .into_any_element()
            }
        }
    }
}

#[test]
fn countdown_does_not_hide_a_code_early_or_wrap_after_expiry() {
    assert_eq!(seconds_left(1001, 0), 2);
    assert_eq!(seconds_left(1001, 1000), 1);
    assert_eq!(seconds_left(1001, 1001), 0);
    assert_eq!(seconds_left(1001, 2000), 0);
}
