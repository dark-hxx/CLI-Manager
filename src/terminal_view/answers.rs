use crate::{style::*, subagents::Source, workspace::Workspace};
use gpui::{
    ClipboardItem, Context, Div, KeyDownEvent, ScrollEvent, ScrollHandle, prelude::*, px, rgb,
};
use std::{
    str::FromStr,
    sync::Arc,
    time::{Duration, SystemTime},
};

type Stamp = (u64, SystemTime);
const PENDING_RETRY: Duration = Duration::from_millis(500);
const POLL_INTERVAL: Duration = Duration::from_millis(1800);
const PENDING_ATTEMPTS: u8 = 6;

#[derive(Default)]
struct PendingReads {
    attempts: u8,
    finished: bool,
}

impl PendingReads {
    fn observe(&mut self, result: &Result<Option<Answers>, ()>) -> bool {
        if self.finished {
            return false;
        }
        match result {
            Ok(Some(answers)) if !answers.items.is_empty() => self.finished = true,
            Err(()) => self.finished = true,
            _ => {
                self.attempts += 1;
                self.finished = self.attempts >= PENDING_ATTEMPTS;
            }
        }
        !self.finished
    }
}
pub(super) const PANEL_MIN: f32 = 0.24;
pub(super) const PANEL_MAX: f32 = 0.76;
const PANEL_DEFAULT: f32 = 0.5;
const BOTTOM_TOLERANCE: f32 = 20.;

struct Answers {
    stamp: Stamp,
    items: Vec<crate::session_history::Answer>,
    limited: bool,
}

fn read(
    source: &Source,
    stamp: Option<Stamp>,
    current: impl Fn() -> bool,
) -> Result<Option<Answers>, ()> {
    if !current() {
        return Err(());
    }
    let Some(tail) = source.answer_tail(stamp).map_err(|_| ())? else {
        return Ok(None);
    };
    let (items, truncated) = crate::session_history::assistant_answers(
        source.tool,
        &source.parent,
        tail.text.as_bytes(),
        current,
    )
    .ok_or(())?;
    Ok(Some(Answers {
        stamp: tail.stamp,
        items,
        limited: tail.limited || truncated,
    }))
}

pub(super) struct Panel {
    pub(super) source: Source,
    pub(super) ratio: f32,
    lifetime: Arc<()>,
    answers: Option<Answers>,
    error: bool,
    font: u8,
    selected: usize,
    list_open: bool,
    list_scroll: ScrollHandle,
    scroll: ScrollHandle,
    at_bottom: bool,
    show_latest: bool,
    preserve_reply: Option<String>,
    pending: bool,
    focus: Option<gpui::FocusHandle>,
}

impl Panel {
    fn new(source: Source, font: u8) -> Self {
        Self {
            source,
            ratio: PANEL_DEFAULT,
            lifetime: Arc::new(()),
            answers: None,
            error: false,
            font,
            selected: 0,
            list_open: false,
            list_scroll: ScrollHandle::new(),
            scroll: ScrollHandle::new(),
            at_bottom: true,
            show_latest: false,
            preserve_reply: None,
            pending: true,
            focus: None,
        }
    }

    fn toggle_list(&mut self) {
        self.list_open = !self.list_open;
        if self.list_open {
            self.list_scroll.scroll_to_item(self.selected);
        }
    }

    fn select(&mut self, index: usize) {
        self.preserve_reply = None;
        self.selected = index;
        self.list_open = false;
        self.list_scroll.scroll_to_item(index);
        self.scroll = ScrollHandle::new();
        self.at_bottom = true;
        self.show_latest = false;
    }

    fn accept(&mut self, result: Result<Option<Answers>, ()>) -> bool {
        match result {
            Ok(Some(answers)) => {
                let prior = self.preserve_reply.as_deref().or_else(|| {
                    self.answers.as_ref().and_then(|old| {
                        (self.selected + 1 < old.items.len())
                            .then(|| old.items.get(self.selected))
                            .flatten()
                            .map(|item| item.key.as_str())
                    })
                });
                let index = prior
                    .and_then(|key| answers.items.iter().position(|item| item.key == key))
                    .unwrap_or_else(|| answers.items.len().saturating_sub(1));
                let changed = self
                    .answers
                    .as_ref()
                    .and_then(|a| a.items.get(self.selected))
                    .map(|item| item.key.as_str())
                    != answers.items.get(index).map(|item| item.key.as_str());
                let answer_changed = self
                    .answers
                    .as_ref()
                    .is_some_and(|old| old.items != answers.items);
                if changed {
                    self.scroll = ScrollHandle::new();
                    self.at_bottom = true;
                    self.show_latest = false;
                }
                self.selected = index;
                self.answers = Some(answers);
                if answer_changed && !self.at_bottom {
                    self.show_latest = true;
                }
                self.preserve_reply = None;
                self.error = false;
                true
            }
            Ok(None) => false,
            Err(()) => {
                self.list_open = false;
                !std::mem::replace(&mut self.error, true)
            }
        }
    }

    fn set_font(&mut self, delta: i8) -> bool {
        let next = self.font.saturating_add_signed(delta).clamp(8, 32);
        let changed = next != self.font;
        self.font = next;
        changed
    }

    fn scroll_to_latest(&mut self) {
        self.scroll.scroll_to_bottom();
        self.at_bottom = true;
        self.show_latest = false;
    }

    fn update_scroll(&mut self) {
        let offset = self.scroll.offset().y;
        let max = self.scroll.max_offset().y;
        let gap = f32::from((max + offset).abs());
        self.at_bottom = max < px(1.) || gap <= BOTTOM_TOLERANCE;
        self.show_latest = !self.at_bottom;
    }
}

fn unwrap_markdown(text: &str) -> &str {
    if let Some((head, body)) = text.trim().split_once('\n')
        && matches!(head.trim(), "```md" | "```markdown")
        && let Some(contents) = body.strip_suffix("\n```")
    {
        return contents;
    }
    text
}

fn safe_external_url(href: &str) -> Option<String> {
    if href.is_empty()
        || href.len() > 4096
        || href.trim() != href
        || href.chars().any(char::is_control)
    {
        return None;
    }
    let parsed = url::Url::parse(href).ok()?;
    matches!(parsed.scheme(), "http" | "https" | "mailto").then(|| parsed.to_string())
}

impl super::Preview {
    fn close_answers(&mut self) {
        if let Some(panel) = self.panel.take() {
            self.reply_selection = panel
                .answers
                .as_ref()
                .and_then(|answers| answers.items.get(panel.selected))
                .map(|item| item.key.clone())
                .or(panel.preserve_reply)
                .map(|key| (panel.source, key));
        }
    }

    fn take_reply_selection(&mut self, source: &Source) -> Option<String> {
        if self
            .reply_selection
            .as_ref()
            .is_some_and(|(saved_source, _)| saved_source == source)
        {
            self.reply_selection.take().map(|(_, key)| key)
        } else {
            None
        }
    }
}

impl Workspace {
    pub(super) fn preview_source(&self, id: u64) -> Option<&Source> {
        let source = self.agents.linked_source(id)?;
        self.agent_can_link(id, source).then_some(source)
    }

    pub(super) fn answers_mut(&mut self, id: u64) -> Option<&mut Panel> {
        self.tabs
            .iter_mut()
            .find(|t| t.id == id)?
            .preview
            .panel
            .as_mut()
    }

    pub(super) fn toggle_answers(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(source) = self.preview_source(id).cloned() else {
            return;
        };
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if tab
            .preview
            .panel
            .as_ref()
            .is_some_and(|panel| panel.source == source)
        {
            tab.preview.close_answers();
            cx.notify();
            return;
        }
        self.refresh_answers(id, cx);
    }

    fn refresh_answers(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(source) = self.preview_source(id).cloned() else {
            return;
        };
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        let mut panel = tab
            .preview
            .panel
            .take()
            .filter(|panel| panel.source == source)
            .unwrap_or_else(|| Panel::new(source.clone(), self.prefs.font_size.clamp(8, 32)));
        // Replace the cancellation token, not the displayed document or its scroll state.
        panel.lifetime = Arc::new(());
        panel.pending = true;
        panel.error = false;
        if panel.focus.is_none() {
            panel.focus = Some(cx.focus_handle());
        }
        panel.preserve_reply = panel
            .answers
            .as_ref()
            .and_then(|answers| answers.items.get(panel.selected))
            .map(|item| item.key.clone())
            .or_else(|| panel.preserve_reply.take())
            .or_else(|| tab.preview.take_reply_selection(&source));
        let life = Arc::downgrade(&panel.lifetime);
        tab.preview.panel = Some(panel);
        cx.notify();
        cx.spawn(async move |view, cx| {
            let mut pending_reads = PendingReads::default();
            let mut force_read = true;
            while life.strong_count() > 0 {
                let Ok(active) = view.update(cx, |ui, cx| {
                    if ui.preview_source(id) != Some(&source) {
                        if let Some(panel) = ui.answers_mut(id)
                            && panel.source == source
                            && life
                                .upgrade()
                                .is_some_and(|token| Arc::ptr_eq(&token, &panel.lifetime))
                            && let Some(tab) = ui.tabs.iter_mut().find(|t| t.id == id)
                        {
                            tab.preview.panel = None;
                            cx.notify();
                        }
                        return None;
                    }
                    if !ui.visible(id) || ui.chat_shown(id) {
                        return None;
                    }
                    ui.answers_mut(id)
                        .map(|p| p.answers.as_ref().map(|a| a.stamp))
                }) else {
                    break;
                };
                if let Some(previous) = active {
                    let stamp = if force_read { None } else { previous };
                    let input = source.clone();
                    let token = life.clone();
                    let result = cx
                        .background_executor()
                        .spawn(async move { read(&input, stamp, || token.strong_count() > 0) })
                        .await;
                    if life.strong_count() == 0 {
                        break;
                    }
                    let pending = pending_reads.observe(&result);
                    let failed = result.is_err();
                    let applied = view.update(cx, |ui, cx| {
                        if ui.visible(id)
                            && !ui.chat_shown(id)
                            && ui.preview_source(id) == Some(&source)
                            && let Some(panel) = ui.answers_mut(id)
                            && life
                                .upgrade()
                                .is_some_and(|token| Arc::ptr_eq(&token, &panel.lifetime))
                        {
                            let pending_changed = panel.pending != pending;
                            panel.pending = pending;
                            if panel.accept(result) || pending_changed {
                                cx.notify();
                            }
                            true
                        } else {
                            false
                        }
                    });
                    if matches!(applied, Ok(true)) {
                        // A failed forced refresh must be retried even when its stamp
                        // equals the last successful read; otherwise the error sticks.
                        force_read = failed;
                    }
                    if pending {
                        cx.background_executor().timer(PENDING_RETRY).await;
                        continue;
                    }
                }
                cx.background_executor().timer(POLL_INTERVAL).await;
            }
        })
        .detach();
    }

    pub(super) fn jump_answer_anchor(&mut self, id: u64, index: usize, cx: &mut Context<Self>) {
        if let Some(panel) = self.answers_mut(id) {
            panel.scroll.scroll_to_top_of_item(index);
            cx.notify();
        }
    }

    pub(super) fn open_markdown_url(&mut self, href: &str, cx: &mut Context<Self>) {
        if let Some(target) = safe_external_url(href) {
            cx.open_url(&target);
        } else {
            self.show(
                self.t(
                    "Markdown 链接协议不受支持",
                    "Unsupported Markdown link protocol",
                ),
                cx,
            );
        }
    }

    fn answer_key_down(
        &mut self,
        id: u64,
        event: &KeyDownEvent,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        // Keep host-reserved shortcuts, but never send preview navigation to the PTY.
        if (modifiers.control && matches!(key, "p" | "k" | "b" | "w"))
            || self
                .prefs
                .appearance
                .shortcut_action(&event.keystroke, true)
                .is_some()
                && !(modifiers.control && matches!(key, "c" | "r" | "+" | "=" | "-" | "0"))
        {
            return;
        }
        cx.stop_propagation();
        if event.prefer_character_input || modifiers.alt || modifiers.platform {
            return;
        }
        if modifiers.control && key == "r" {
            self.refresh_answers(id, cx);
            return;
        }
        if modifiers.control && key == "c" {
            if let Some(body) = self
                .answers_mut(id)
                .and_then(|panel| panel.answers.as_ref()?.items.get(panel.selected))
            {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    unwrap_markdown(&body.text).to_owned(),
                ));
                self.show(self.t("已复制回答", "Reply copied"), cx);
            }
            return;
        }
        let default_font = self.prefs.font_size.clamp(8, 32);
        let Some(panel) = self.answers_mut(id) else {
            return;
        };
        if modifiers.control {
            match key {
                "+" | "=" => {
                    panel.set_font(1);
                }
                "-" => {
                    panel.set_font(-1);
                }
                "0" => panel.font = default_font,
                _ => return,
            }
            cx.notify();
            return;
        }
        match key {
            "escape" if !panel.list_open => {
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.preview.close_answers();
                }
                window.focus(&self.focus, cx);
                cx.notify();
            }
            "enter" | "space" => {
                panel.toggle_list();
                cx.notify();
            }
            "escape" if panel.list_open => {
                panel.list_open = false;
                cx.stop_propagation();
                cx.notify();
            }
            "up" | "down" if panel.list_open => {
                let count = panel.answers.as_ref().map_or(0, |a| a.items.len());
                if count > 0 {
                    let delta = if event.keystroke.key == "up" {
                        -1isize
                    } else {
                        1
                    };
                    let current = panel.selected as isize;
                    let next = (current + delta).clamp(0, count as isize - 1) as usize;
                    panel.select(next);
                    panel.list_open = true;
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "home" if panel.list_open => {
                if panel.answers.as_ref().is_some_and(|a| !a.items.is_empty()) {
                    panel.select(0);
                    panel.list_open = true;
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "end" if panel.list_open => {
                if let Some(last) = panel
                    .answers
                    .as_ref()
                    .and_then(|a| a.items.len().checked_sub(1))
                {
                    panel.select(last);
                    panel.list_open = true;
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "end" => {
                panel.scroll_to_latest();
                cx.notify();
            }
            "home" => {
                panel.scroll.set_offset(gpui::point(px(0.), px(0.)));
                cx.notify();
            }
            "up" | "down" | "pageup" | "pagedown" => {
                let step = if matches!(key, "pageup" | "pagedown") {
                    300.
                } else {
                    36.
                };
                let delta = if matches!(key, "up" | "pageup") {
                    step
                } else {
                    -step
                };
                let mut offset = panel.scroll.offset();
                offset.y = (offset.y + px(delta)).clamp(-panel.scroll.max_offset().y, px(0.));
                panel.scroll.set_offset(offset);
                panel.update_scroll();
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn answer_panel(&self, id: u64, panel: &Panel, p: Theme, cx: &Context<Self>) -> Div {
        let items = panel
            .answers
            .as_ref()
            .map(|s| s.items.as_slice())
            .unwrap_or_default();
        let selected = panel.selected;
        let content = items.get(selected);
        let label = if panel.error {
            self.t(
                "读取失败，请检查关联会话与历史来源",
                "Check the linked session and history source",
            )
        } else if panel.answers.is_none() {
            self.t("正在读取…", "Loading…")
        } else if panel.pending && panel.answers.as_ref().is_some_and(|a| a.items.is_empty()) {
            self.t(
                "暂无完整助手回答，仍在等待会话记录写入",
                "No complete assistant reply yet; waiting for the session log",
            )
        } else {
            self.t("暂无助手回答", "No assistant replies yet")
        };
        let answer_count = items.len();
        let selected_for_key = selected;
        let reading_older = selected + 1 < answer_count;
        let selected_label = content.map(|item| {
            let time = item
                .timestamp
                .as_deref()
                .and_then(|raw| jiff::Timestamp::from_str(raw).ok())
                .map(|timestamp| {
                    timestamp
                        .to_zoned(jiff::tz::TimeZone::system())
                        .strftime("%Y-%m-%d %H:%M")
                        .to_string()
                });
            time.map_or_else(
                || format!("{} · {}", selected + 1, item.source_index),
                |time| format!("{} · {}", selected + 1, time),
            )
        });
        let view = cx.entity().downgrade();
        let zoom = gpui::canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let view = view.clone();
                window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture
                        && bounds.contains(&event.position)
                        && event.modifiers.control
                    {
                        let _ = view.update(cx, |ui, cx| {
                            if let Some(panel) = ui.answers_mut(id) {
                                let delta = f32::from(event.delta.pixel_delta(px(18.)).y);
                                if panel.set_font(delta.signum() as i8) {
                                    cx.notify();
                                }
                            }
                        });
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_full();
        col()
            .relative()
            .min_w_0()
            .overflow_hidden()
            .bg(rgb(p.panel))
            .text_color(rgb(p.text))
            .when_some(panel.focus.as_ref(), |el, focus| el.track_focus(focus))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |ui, _, window, cx| {
                    if let Some(focus) = ui.answers_mut(id).and_then(|panel| panel.focus.as_ref()) {
                        window.focus(focus, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(move |ui, event: &KeyDownEvent, window, cx| {
                ui.answer_key_down(id, event, window, cx);
            }))
            .child(
                row()
                    .flex_none()
                    .px(px(6.))
                    .min_h(px(40.))
                    .flex_wrap()
                    .gap(px(4.))
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .child(
                        p.button(("answer-select", id), "")
                            .child(format!(
                                "{} {} / {}{}  ⌄",
                                self.t("回答", "Reply"),
                                if content.is_some() { selected + 1 } else { 0 },
                                answer_count,
                                selected_label
                                    .as_deref()
                                    .and_then(|label| label.split_once('·').map(|(_, value)| value))
                                    .map(|value| format!(" · {value}"))
                                    .unwrap_or_default()
                            ))
                            .min_w_0()
                            .truncate()
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if let Some(panel) = ui.answers_mut(id) {
                                    panel.toggle_list();
                                    cx.notify();
                                }
                            })),
                    )
                    .child(gpui::div().flex_1())
                    .when(content.is_some(), |el| {
                        el.child(
                            p.icon_button(("copy-answer", id), COPY)
                                .tooltip(p.tip(self.t("复制 Markdown", "Copy Markdown")))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if let Some(panel) = ui.answers_mut(id)
                                        && let Some(body) = panel
                                            .answers
                                            .as_ref()
                                            .and_then(|a| a.items.get(panel.selected))
                                    {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            unwrap_markdown(&body.text).to_owned(),
                                        ));
                                        ui.show(ui.t("已复制回答", "Reply copied"), cx);
                                    }
                                })),
                        )
                    })
                    .when(reading_older, |el| {
                        el.child(
                            p.icon_button(("latest-answer", id), "ArrowDown")
                                .tooltip(p.tip(self.t("跳到最新回答", "Go to latest reply")))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if let Some(panel) = ui.answers_mut(id) {
                                        let last = panel
                                            .answers
                                            .as_ref()
                                            .map_or(0, |a| a.items.len().saturating_sub(1));
                                        panel.select(last);
                                        panel.scroll_to_latest();
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .child(
                        p.icon_button(("answer-font-smaller", id), "Minus")
                            .tooltip(p.tip(self.t("缩小字号", "Decrease font size")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if let Some(panel) = ui.answers_mut(id) {
                                    panel.set_font(-1);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        p.button(("answer-font-reset", id), "")
                            .child(panel.font.to_string())
                            .tooltip(p.tip(self.t("恢复默认字号", "Reset font size")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                let font = ui.prefs.font_size.clamp(8, 32);
                                if let Some(panel) = ui.answers_mut(id) {
                                    panel.font = font;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        p.icon_button(("answer-font-larger", id), "Plus")
                            .tooltip(p.tip(self.t("增大字号", "Increase font size")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if let Some(panel) = ui.answers_mut(id) {
                                    panel.set_font(1);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        p.icon_button(("refresh-answer", id), REFRESH)
                            .tooltip(p.tip(self.t("刷新回答", "Refresh replies")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.refresh_answers(id, cx);
                            })),
                    )
                    .child(
                        p.icon_button(("close-answer", id), CROSS)
                            .tooltip(p.tip(self.t("关闭预览", "Close preview")))
                            .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_answers(id, cx))),
                    ),
            )
            .when(panel.list_open, |el| {
                el.child(
                    p.floating_menu(("answer-list", id))
                        .track_scroll(&panel.list_scroll)
                        .min_h_0()
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .children(items.iter().enumerate().map(|(i, body)| {
                            row()
                                .id(("reply", i))
                                .w_full()
                                .h(px(32.))
                                .gap(px(8.))
                                .px(px(8.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .text_size(gpui::rems(12.5 / 16.))
                                .when(i == selected_for_key, |e| {
                                    e.bg(rgb(p.active))
                                        .border_l_2()
                                        .border_color(rgb(p.accent))
                                        .text_color(rgb(p.text))
                                })
                                .when(i != selected_for_key, |e| e.text_color(rgb(p.sub)))
                                .child(
                                    text(format!("{:>2}", i + 1), 11., p.muted)
                                        .w(px(24.))
                                        .flex_none(),
                                )
                                .child(
                                    text(
                                        body.text
                                            .lines()
                                            .next()
                                            .unwrap_or("")
                                            .chars()
                                            .take(100)
                                            .collect::<String>(),
                                        12.5,
                                        if i == selected_for_key { p.text } else { p.sub },
                                    )
                                    .truncate()
                                    .min_w_0()
                                    .flex_1(),
                                )
                                .when(i == selected_for_key, |e| {
                                    e.child(text("●", 8., p.accent).flex_none().mr(px(2.)))
                                })
                                .when(i != selected_for_key, |e| {
                                    e.hover(move |s| s.bg(rgb(p.hover)))
                                })
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if let Some(panel) = ui.answers_mut(id) {
                                        panel.select(i);
                                        cx.notify();
                                    }
                                }))
                        })),
                )
            })
            .when(panel.error && content.is_some(), |el| {
                el.child(
                    text(
                        self.t(
                            "读取失败，正在显示上次回答；可刷新重试",
                            "Read failed; showing previous replies. Refresh to retry",
                        ),
                        11.,
                        p.sub,
                    )
                    .px(px(12.)),
                )
            })
            .when(panel.answers.as_ref().is_some_and(|s| s.limited), |el| {
                el.child(
                    text(
                        self.t("仅显示近期可读内容", "Recent readable content only"),
                        11.,
                        p.sub,
                    )
                    .px(px(12.)),
                )
            })
            .child(
                col()
                    .on_children_prepainted({
                        let scroll = panel.scroll.clone();
                        let view = cx.entity().downgrade();
                        let at_bottom = panel.at_bottom;
                        move |_, window, _| {
                            let max = f32::from(scroll.max_offset().y);
                            let gap = (max + f32::from(scroll.offset().y)).abs();
                            if at_bottom != (max < 1. || gap <= BOTTOM_TOLERANCE) {
                                let view = view.clone();
                                window.on_next_frame(move |_, cx| {
                                    let _ = view.update(cx, |ui, cx| {
                                        if let Some(panel) = ui.answers_mut(id) {
                                            panel.update_scroll();
                                            cx.notify();
                                        }
                                    });
                                });
                            }
                        }
                    })
                    .id(("answer-content", id))
                    .min_h_0()
                    .flex_1()
                    .relative()
                    .track_scroll(&panel.scroll)
                    .overflow_y_scroll()
                    .px(px(14.))
                    .py(px(12.))
                    .gap(px(9.))
                    .when(content.is_none(), |el| el.child(text(label, 13., p.sub)))
                    .when_some(content, |el, body| {
                        el.children(super::markdown::render(
                            unwrap_markdown(&body.text),
                            self.prefs.appearance.mono_font(),
                            p,
                            panel.font as f32,
                            id,
                            self.t(
                                "预览内容较长，已限制格式化范围；复制可获取完整 Markdown",
                                "Preview formatting limited; copy for the full Markdown",
                            ),
                            cx,
                        ))
                    })
                    .when(panel.show_latest && content.is_some(), |el| {
                        el.child(
                            p.button(("answer-back-latest", id), "↓")
                                .absolute()
                                .bottom(px(12.))
                                .right(px(16.))
                                .tooltip(p.tip(self.t("回到底部", "Back to latest")))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if let Some(panel) = ui.answers_mut(id) {
                                        panel.scroll_to_latest();
                                        cx.notify();
                                    }
                                })),
                        )
                    }),
            )
            .child(zoom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tool;
    use serde_json::json;
    use std::{fs, io::Write, path::Path};

    fn fixture(root: &Path) -> Source {
        let id = "12345678-1234-1234-1234-123456789abc";
        Source {
            tool: Tool::Codex,
            root: root.to_owned(),
            cwd: root.to_owned(),
            parent: id.into(),
            file: root.join(format!("rollout-{id}.jsonl")),
        }
    }

    fn message(role: &str, body: &str) -> String {
        json!({"type":"response_item", "payload":{"type":"message","role":role,
            "content":[{"type":"output_text", "text":body}]}})
        .to_string()
    }

    #[test]
    fn preview_tracks_only_complete_assistant_replies_in_linked_session() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let source = fixture(root.path());
        let header =
            json!({"type":"session_meta","payload":{"id":source.parent, "cwd":source.cwd}});
        let mut log = fs::File::create(&source.file)?;
        writeln!(log, "{header}")?;
        writeln!(log, "{}", message("user", "问题"))?;
        writeln!(log, "{}", message("tool", "工具"))?;
        write!(log, "{}", message("assistant", "回答"))?;
        let empty = read(&source, None, || true).unwrap().unwrap();
        assert!(empty.items.is_empty());
        assert!(read(&source, Some(empty.stamp), || true).unwrap().is_none());
        writeln!(log)?;
        let loaded = read(&source, Some(empty.stamp), || true).unwrap().unwrap();
        assert_eq!(
            loaded
                .items
                .iter()
                .map(|item| item.text.as_str())
                .collect::<Vec<_>>(),
            ["回答"]
        );
        assert_eq!(loaded.items[0].source_index, 4);
        assert!(loaded.items[0].key.starts_with("record:codex:id:"));
        assert!(!loaded.limited);
        assert!(read(&source, None, || false).is_err());
        let mut other = source.clone();
        other.cwd = tempfile::tempdir()?.path().to_owned();
        assert!(read(&other, None, || true).is_err());
        let mismatch = json!({"type":"session_meta","payload":{"id":"01234567-abcd-4321-8abc-000000000000", "cwd":source.cwd}});
        writeln!(log, "{mismatch}")?;
        assert!(read(&source, None, || true).is_err());
        Ok(())
    }

    #[test]
    fn preview_follows_latest_unless_reading_earlier_reply_and_clears_on_error() {
        let mut panel = Panel::new(fixture(Path::new(".")), 14);
        let answers = |replies: &[&str]| {
            Ok(Some(Answers {
                items: replies
                    .iter()
                    .enumerate()
                    .map(|(index, text)| crate::session_history::Answer {
                        text: (*text).to_owned(),
                        key: if text.starts_with("first") {
                            "test:first".into()
                        } else {
                            format!("test:{text}")
                        },
                        timestamp: None,
                        source_index: index + 1,
                    })
                    .collect(),
                limited: false,
                stamp: (0, SystemTime::UNIX_EPOCH),
            }))
        };
        assert!(panel.accept(answers(&["first", "second"])));
        assert_eq!(panel.selected, 1);
        panel.accept(answers(&["first", "second", "third"]));
        assert_eq!(panel.selected, 2);
        panel.select(1);
        panel.accept(answers(&["second", "third", "fourth"]));
        assert_eq!(panel.selected, 0);
        assert!(!panel.accept(Ok(None)));
        assert!(panel.accept(Err(())));
        assert!(panel.answers.is_some() && panel.error);
        assert_eq!(panel.selected, 0);
        assert!(!panel.accept(Err(())));
        panel.accept(answers(&["second", "third", "fourth", "fifth"]));
        assert_eq!(panel.selected, 0);
        assert!(!panel.error);
        assert!(!panel.set_font(0));
        assert!(panel.set_font(1));
        assert_eq!(panel.font, 15);
        assert!(panel.set_font(-20));
        assert_eq!(panel.font, 8);
        panel.font = 32;
        assert!(!panel.set_font(1));
        panel.scroll_to_latest();
        assert!(panel.at_bottom && !panel.show_latest);
        let token = Arc::downgrade(&panel.lifetime);
        drop(panel);
        assert!(token.upgrade().is_none());
    }

    #[test]
    fn preview_refresh_preserves_explicit_reply_and_missing_reply_falls_back() {
        let mut panel = Panel::new(fixture(Path::new(".")), 14);
        let answers = |items: &[&str]| {
            Ok(Some(Answers {
                items: items
                    .iter()
                    .enumerate()
                    .map(|(index, text)| crate::session_history::Answer {
                        text: (*text).to_owned(),
                        key: if text.starts_with("first") {
                            "test:first".into()
                        } else {
                            format!("test:{text}")
                        },
                        timestamp: None,
                        source_index: index + 1,
                    })
                    .collect(),
                limited: false,
                stamp: (0, SystemTime::UNIX_EPOCH),
            }))
        };
        panel.preserve_reply = Some("test:second".into());
        panel.accept(answers(&["first", "second", "third"]));
        assert_eq!(panel.selected, 1);
        assert!(panel.preserve_reply.is_none());
        panel.accept(answers(&["first", "third", "fourth"]));
        assert_eq!(panel.selected, 2);
        panel.accept(answers(&["first", "third", "fourth", "fifth"]));
        assert_eq!(panel.selected, 3);
        panel.select(0);
        panel.scroll.set_offset(gpui::point(px(0.), px(-75.)));
        panel.accept(answers(&["first", "third", "fourth", "fifth", "sixth"]));
        assert_eq!(panel.selected, 0);
        assert_eq!(panel.scroll.offset().y, px(-75.));
        panel.preserve_reply = Some("test:first".into());
        panel.accept(answers(&["first updated", "second", "third"]));
        assert_eq!(panel.selected, 0);
        assert_eq!(panel.scroll.offset().y, px(-75.));
    }

    #[test]
    fn selector_reopens_without_resetting_reply_or_document_scroll() {
        let mut panel = Panel::new(fixture(Path::new(".")), 14);
        panel.accept(Ok(Some(Answers {
            items: (0..80)
                .map(|index| crate::session_history::Answer {
                    text: format!("Synthetic reply {index}"),
                    key: format!("test:{index}"),
                    timestamp: None,
                    source_index: index + 1,
                })
                .collect(),
            limited: false,
            stamp: (0, SystemTime::UNIX_EPOCH),
        })));
        assert_eq!(panel.selected, 79);
        panel.scroll.set_offset(gpui::point(px(0.), px(-75.)));
        panel.toggle_list();
        assert!(panel.list_open);
        assert_eq!(panel.selected, 79);
        assert_eq!(panel.scroll.offset().y, px(-75.));
        panel.toggle_list();
        assert!(!panel.list_open);
        panel.preserve_reply = Some("test:79".into());
        panel.show_latest = true;
        panel.at_bottom = false;
        panel.select(0);
        assert_eq!(panel.selected, 0);
        assert!(!panel.list_open);
        assert!(panel.preserve_reply.is_none());
        assert_eq!(panel.scroll.offset().y, px(0.));
        assert!(panel.at_bottom && !panel.show_latest);
        panel.toggle_list();
        assert!(panel.list_open);
        assert_eq!(panel.selected, 0);
        panel.select(79);
        assert_eq!(panel.selected, 79);
        assert!(!panel.list_open);
        // The visibility of the requested item is resolved by GPUI during prepaint;
        // this state test does not assert pixel/layout scrolling without a window.
    }

    #[test]
    fn closing_releases_reply_but_keeps_source_scoped_selection_key() {
        let source = fixture(Path::new("."));
        let other_source = fixture(Path::new("other"));
        let mut preview = super::super::Preview::default();
        let mut panel = Panel::new(source.clone(), 14);
        panel.accept(Ok(Some(Answers {
            items: ["first", "second", "third"]
                .into_iter()
                .enumerate()
                .map(|(index, text)| crate::session_history::Answer {
                    text: text.into(),
                    key: format!("test:{text}"),
                    timestamp: None,
                    source_index: index + 1,
                })
                .collect(),
            limited: false,
            stamp: (0, SystemTime::UNIX_EPOCH),
        })));
        // Establish the non-latest selection after data has been loaded; the
        // initial accept intentionally follows the newest answer.
        panel.select(0);
        preview.panel = Some(panel);
        preview.close_answers();
        assert!(preview.panel.is_none());
        assert_eq!(
            preview.reply_selection,
            Some((source.clone(), "test:first".into()))
        );
        assert!(preview.take_reply_selection(&other_source).is_none());
        assert_eq!(
            preview.take_reply_selection(&source),
            Some("test:first".into())
        );
        assert!(preview.reply_selection.is_none());

        let mut reopened = Panel::new(source, 14);
        reopened.preserve_reply = Some("test:first".into());
        reopened.accept(Ok(Some(Answers {
            items: ["second", "first", "third"]
                .into_iter()
                .enumerate()
                .map(|(index, text)| crate::session_history::Answer {
                    text: text.into(),
                    key: format!("test:{text}"),
                    timestamp: None,
                    source_index: index + 1,
                })
                .collect(),
            limited: false,
            stamp: (0, SystemTime::UNIX_EPOCH),
        })));
        assert_eq!(reopened.selected, 1);
    }

    #[test]
    fn pending_reads_bound_unchanged_and_empty_results_and_stop_on_success_or_error() {
        let empty = || {
            Ok(Some(Answers {
                items: vec![],
                limited: false,
                stamp: (0, SystemTime::UNIX_EPOCH),
            }))
        };
        let mut pending = PendingReads::default();
        assert!(pending.observe(&empty()));
        for _ in 1..PENDING_ATTEMPTS - 1 {
            assert!(pending.observe(&Ok(None)));
        }
        assert!(!pending.observe(&Ok(None)));
        // Changed-but-still-empty logs must not restart a spent fast-retry budget.
        assert!(!pending.observe(&empty()));
        let mut failed = PendingReads::default();
        assert!(!failed.observe(&Err(())));
        assert!(!failed.observe(&empty()));
        let mut loaded = PendingReads::default();
        assert!(!loaded.observe(&Ok(Some(Answers {
            items: vec![crate::session_history::Answer {
                text: "done".into(),
                key: "test:done".into(),
                timestamp: None,
                source_index: 1,
            }],
            limited: false,
            stamp: (0, SystemTime::UNIX_EPOCH),
        }))));
        assert!(!loaded.observe(&empty()));
    }

    #[test]
    fn preview_unwraps_markdown_documents_but_not_code_samples() {
        assert_eq!(unwrap_markdown("```markdown\n# 标题\n```"), "# 标题");
        let sample = "```rust\nfn main() {}\n```";
        assert_eq!(unwrap_markdown(sample), sample);
    }

    #[test]
    fn answer_urls_require_explicit_safe_schemes() {
        assert!(safe_external_url("https://example.test/path").is_some());
        assert!(safe_external_url("mailto:help@example.test").is_some());
        for href in [
            "javascript:alert(1)",
            "file:///private/x",
            "data:text/plain,x",
            "//example.test/path",
            "https://example.test/\n@evil.test",
        ] {
            assert!(safe_external_url(href).is_none());
        }
    }
}
