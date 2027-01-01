//! 工作途中发出的消息：排队等本轮结束，或插队进当前这一轮。
//! 回车按「设置 → 对话模式」里选的方式，Ctrl+回车或发送键旁边的按钮用另一种。
//!
//! 插队就是现在交给 CLI：Codex 与 Claude Code 都会在当前步骤完成后把它并进同一轮；
//! 这时中断本轮，它们会立即发出还没送达的几句。Antigravity CLI 收下后仍要等整轮结束，所以只有排队。
use super::{SETTLED, View, command};
use crate::{settings::mix, style::*, workspace::Workspace};
use gpui::{Context, Div, Stateful, prelude::*, px, rgb};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Way {
    Queue,
    Jump,
}

impl Way {
    fn other(self) -> Self {
        match self {
            Self::Queue => Self::Jump,
            Self::Jump => Self::Queue,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Send,
    Edit,
    Cancel,
}

pub(super) struct Queued {
    id: u64,
    pub(super) text: String,
    /// 等前一条写完就插进本轮，不等本轮结束。
    jump: bool,
}

impl View {
    /// 现在发不了就排进去并返回 None，否则把文字还回来，由调用方马上发。
    fn enqueue(&mut self, text: String, way: Way) -> Option<String> {
        // CLI 工作时大多不接受命令，插队会丢，一律等本轮结束。
        let jump = way == Way::Jump && !command(&text);
        // 正在回答提问时不排队，否则它会一直等下去。
        let asking = self.screen.is_asking() && !self.sending;
        // 停下的排队不挡新消息：先发这一条，之后的照常接着发。
        let waiting = !self.paused && !self.queue.is_empty() && !jump;
        let wait = self.booting || self.sending || waiting || (self.working && !jump);
        if asking || !wait {
            return Some(text);
        }
        self.next += 1;
        let item = Queued {
            id: self.next,
            text,
            jump,
        };
        let at = if jump {
            self.queue.iter().take_while(|item| item.jump).count()
        } else {
            self.queue.len()
        };
        self.queue.insert(at, item);
        None
    }

    /// 轮到下一条时取出来。插队的只等前一条写完，其余要等本轮真正结束。
    pub(super) fn next_queued(&mut self, busy: bool) -> Option<Queued> {
        let open = self.alive
            && !self.identity.stray()
            && !self.booting
            && !self.paused
            && !self.sending
            && !self.screen.waiting_user();
        let over = !busy
            && self.pending.is_none()
            && self.idle_since.is_none_or(|at| at.elapsed() >= SETTLED);
        let jump = self.queue.front()?.jump;
        (open && (jump || over))
            .then(|| self.queue.pop_front())
            .flatten()
    }
}

impl Workspace {
    /// 这个 CLI 能不能把消息并进正在跑的一轮。
    pub(super) fn chat_jumps(&self, id: u64) -> bool {
        self.chat_cli(id).is_some_and(|cli| cli.jumps())
    }

    /// 工作途中按回车是排队还是插队。
    pub(super) fn chat_way(&self, id: u64) -> Way {
        if self.chat_options().queue || !self.chat_jumps(id) {
            Way::Queue
        } else {
            Way::Jump
        }
    }

    /// 发出输入框里的内容。`other` 表示这一次用另一种方式。
    pub(super) fn chat_submit(&mut self, id: u64, other: bool, cx: &mut Context<Self>) {
        if self.chat(id).is_none_or(|view| view.composer.blank()) || !self.chat_open(id, cx) {
            return;
        }
        let way = self.chat_way(id);
        let other = other && self.chat_jumps(id);
        let way = if other { way.other() } else { way };
        if let Some(view) = self.chat_mut(id) {
            let text = view.composer.take();
            self.chat_deliver(id, text, way, cx);
        }
    }

    /// 马上发，或排队等着。
    pub(super) fn chat_deliver(&mut self, id: u64, text: String, way: Way, cx: &mut Context<Self>) {
        if !self.chat_open(id, cx) {
            return;
        }
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        match view.enqueue(text, way) {
            Some(text) => self.chat_send(id, text, cx),
            None => cx.notify(),
        }
    }

    pub(crate) fn chat_send_template(
        &mut self,
        id: u64,
        text: String,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.chat_shown(id) || !self.chat_open(id, cx) {
            return false;
        }
        let clean: String = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect();
        let clean = clean.trim().to_owned();
        if clean.is_empty() {
            return false;
        }
        let way = self.chat_way(id);
        self.chat_deliver(id, clean, way, cx);
        true
    }

    /// 排队中的一条：立即发出、移回输入框或取消。
    fn chat_queued(&mut self, id: u64, item: u64, act: Act, cx: &mut Context<Self>) {
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        if act == Act::Send && (view.booting || view.sending || view.screen.waiting_user()) {
            return;
        }
        let Some(index) = view.queue.iter().position(|q| q.id == item) else {
            return;
        };
        let Some(queued) = view.queue.remove(index) else {
            return;
        };
        match act {
            Act::Send => self.chat_send(id, queued.text, cx),
            Act::Edit => view.composer.restore(queued.text),
            Act::Cancel => {}
        }
        cx.notify();
    }

    /// 工作途中写了字时，发送键旁边的另一种方式：回车排队时是「插队」，回车插队时是「排队」。
    pub(super) fn chat_other_way(
        &self,
        id: u64,
        view: &View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !view.working
            || view.composer.blank()
            || view.screen.waiting_user()
            || !self.chat_jumps(id)
        {
            return None;
        }
        let (glyph, label, tip) = match self.chat_way(id).other() {
            Way::Jump => (
                "Zap",
                self.t("插队", "Jump in"),
                self.t(
                    "插队：当前步骤完成后就交给 CLI（Ctrl+回车）",
                    "Jump in after the current step (Ctrl+Enter)",
                ),
            ),
            Way::Queue => (
                "ListPlus",
                self.t("排队", "Queue"),
                self.t(
                    "排队：本轮结束后按顺序发送（Ctrl+回车）",
                    "Queue for after this turn (Ctrl+Enter)",
                ),
            ),
        };
        Some(
            row()
                .id(("chat-other-way", id))
                .flex_none()
                .h(px(26.))
                .px(px(9.))
                .gap(px(4.))
                .rounded_full()
                .border_1()
                .border_color(rgb(p.line))
                .cursor_pointer()
                .hover(move |s| s.border_color(rgb(mix(p.line, p.accent, 55))))
                .child(icon(glyph, 12., p.accent))
                .child(text(label, 12., p.sub))
                .tooltip(p.tip(tip))
                .on_click(cx.listener(move |ui, _, _, cx| ui.chat_submit(id, true, cx))),
        )
    }

    /// 已经插队、CLI 还没收下的几句。
    pub(super) fn chat_inserted(&self, view: &View, p: Theme) -> Option<Div> {
        if view.inserted.is_empty() {
            return None;
        }
        let word = self.picture_word();
        let rows = view.inserted.iter().map(|item| {
            row()
                .w_full()
                .min_w_0()
                .gap(px(8.))
                .px(px(9.))
                .py(px(5.))
                .rounded(px(9.))
                .border_1()
                .border_dashed()
                .border_color(rgb(p.line))
                .bg(rgb(mix(p.panel, p.text, 4)))
                .opacity(0.85)
                .child(icon("Zap", 12., p.accent))
                .child(
                    text(view.composer.caption(&item.text, word), 12., p.text)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(
                    text(
                        self.t(
                            "已插队 · 当前步骤完成后送达",
                            "Jumped in · delivered after this step",
                        ),
                        11.,
                        p.muted,
                    )
                    .flex_none(),
                )
        });
        Some(col().w_full().min_w_0().gap(px(5.)).children(rows))
    }

    pub(super) fn chat_queue(
        &self,
        id: u64,
        view: &View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        if view.queue.is_empty() {
            return None;
        }
        let word = self.picture_word();
        let rows = view.queue.iter().enumerate().map(|(index, item)| {
            let key = item.id;
            let state = match (index, view.paused) {
                _ if item.jump => self.t("即将插队", "Jumping in").to_owned(),
                (0, true) => self.t("已停下，不会自动发送", "Paused").to_owned(),
                (0, false) if view.working => self
                    .t("排队中 · 本轮结束后发送", "Queued · sends after this turn")
                    .to_owned(),
                (0, false) => self.t("即将发送", "Sending soon").to_owned(),
                _ => format!("{} {}", self.t("排队第", "Queued #"), index + 1),
            };
            let button = |name: &'static str, glyph: &'static str, tip, act: Act| {
                row()
                    .id((name, key as usize))
                    .flex_none()
                    .p(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(mix(p.panel, p.text, 8))))
                    .child(icon(glyph, 14., p.muted))
                    .tooltip(p.tip(tip))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.chat_queued(id, key, act, cx)))
            };
            let (label, tip) = if view.working {
                (
                    self.t("插队", "Jump in"),
                    self.t(
                        "不等本轮结束，当前步骤完成后就交给 CLI",
                        "Deliver after the current step instead of after this turn",
                    ),
                )
            } else {
                (
                    self.t("发送", "Send"),
                    self.t(
                        "现在发送，之后的照常自动发送",
                        "Send now; the rest follow as usual",
                    ),
                )
            };
            row()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(px(8.))
                .child(icon("ListPlus", 13., p.muted).mt(px(2.)))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(text(state, 12., p.muted))
                        .child(
                            text(view.composer.caption(&item.text, word), 12., p.text)
                                .line_clamp(2)
                                .whitespace_normal(),
                        ),
                )
                .children((!view.working || self.chat_jumps(id)).then(|| {
                    row()
                        .id(("chat-queue-now", key as usize))
                        .flex_none()
                        .gap(px(4.))
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(icon("Zap", 12., p.accent))
                        .child(text(label, 12., p.accent))
                        .tooltip(p.tip(tip))
                        .on_click(
                            cx.listener(move |ui, _, _, cx| ui.chat_queued(id, key, Act::Send, cx)),
                        )
                }))
                .child(button(
                    "chat-queue-edit",
                    PEN,
                    self.t("移回输入框", "Back to the message box"),
                    Act::Edit,
                ))
                .child(button(
                    "chat-queue-drop",
                    CROSS,
                    self.t("取消这条", "Discard"),
                    Act::Cancel,
                ))
        });
        Some(
            col()
                .w_full()
                .gap(px(4.))
                .pb(px(8.))
                .border_b_1()
                .border_color(rgb(p.line))
                .children(rows),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn working() -> View {
        let mut view = View::new();
        view.booting = false;
        view.working = true;
        view
    }

    fn waiting(view: &View) -> Vec<&str> {
        view.queue.iter().map(|item| item.text.as_str()).collect()
    }

    #[test]
    fn a_message_waits_for_the_turn_or_joins_it() {
        let mut view = working();
        assert!(view.enqueue("一".into(), Way::Queue).is_none());
        // 插队的不受前面排队的影响，马上发。
        assert_eq!(view.enqueue("急".into(), Way::Jump).as_deref(), Some("急"));
        assert!(view.next_queued(true).is_none());
        // 上一条还在写，就排在最前面，写完立即插进去。
        view.sending = true;
        assert!(view.enqueue("急一".into(), Way::Jump).is_none());
        assert!(view.enqueue("急二".into(), Way::Jump).is_none());
        assert_eq!(waiting(&view), ["急一", "急二", "一"]);
        assert!(view.next_queued(true).is_none());
        view.sending = false;
        assert_eq!(view.next_queued(true).unwrap().text, "急一");
        assert_eq!(view.next_queued(true).unwrap().text, "急二");
        assert!(view.next_queued(true).is_none());
        // 本轮结束，稳定之后才轮到排队的。
        view.working = false;
        view.idle_since = Some(Instant::now());
        assert!(view.next_queued(false).is_none());
        view.idle_since = Instant::now().checked_sub(SETTLED);
        assert_eq!(view.next_queued(false).unwrap().text, "一");
    }

    #[test]
    fn commands_never_jump_in() {
        let mut view = working();
        assert!(view.enqueue("/compact".into(), Way::Jump).is_none());
        assert!(!view.queue[0].jump);
        assert!(view.next_queued(true).is_none());
    }

    #[test]
    fn nothing_goes_out_before_the_cli_is_ready() {
        let mut view = working();
        view.booting = true;
        assert!(view.enqueue("急".into(), Way::Jump).is_none());
        assert!(view.next_queued(true).is_none());
        view.booting = false;
        view.paused = true;
        assert!(view.next_queued(true).is_none());
        view.paused = false;
        assert!(view.next_queued(true).is_some());
        // 空闲时两种方式都直接发。
        view.working = false;
        assert!(view.enqueue("好".into(), Way::Queue).is_some());
        assert!(view.enqueue("好".into(), Way::Jump).is_some());
    }

    #[test]
    fn queued_messages_wait_while_answering_a_prompt() {
        let mut view = working();
        assert!(view.enqueue("下一轮再发".into(), Way::Queue).is_none());
        view.working = false;
        view.idle_since = Instant::now().checked_sub(SETTLED);
        view.screen.asking = Some(crate::cli::screen::Asking {
            context: String::new(),
            title: "用哪个？".into(),
            back: crate::cli::screen::Back::Escape,
        });
        // 等待手动填写回答时，排队中的普通消息绝不能抢发进回答框。
        assert!(view.next_queued(false).is_none());
        // 用户此刻提交的回答则必须立刻发出，不进队列。
        assert_eq!(
            view.enqueue("MySQL".into(), Way::Queue).as_deref(),
            Some("MySQL")
        );
        assert_eq!(waiting(&view), ["下一轮再发"]);
        // 回答结束后才继续发排队的普通消息。
        view.screen.asking = None;
        assert_eq!(view.next_queued(false).unwrap().text, "下一轮再发");
    }

    #[test]
    fn queued_messages_wait_while_confirming_a_prompt() {
        let mut view = working();
        assert!(view.enqueue("确认后再发".into(), Way::Queue).is_none());
        view.working = false;
        view.idle_since = Instant::now().checked_sub(SETTLED);
        view.screen.confirm = Some(crate::cli::screen::Confirm {
            title: "Notice".into(),
            detail: String::new(),
            hint: "enter to continue · esc to cancel".into(),
            cancelable: true,
        });
        assert!(view.next_queued(false).is_none());
        view.screen.confirm = None;
        assert_eq!(view.next_queued(false).unwrap().text, "确认后再发");
    }
}
