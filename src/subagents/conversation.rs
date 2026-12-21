use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};

use gpui::{
    ClipboardItem, Context, Div, FollowMode, FontWeight, HighlightStyle, ListAlignment, ListOffset,
    ListState, Pixels, StyledText, div, list, prelude::*, px, relative, rgb,
};

use super::parse::{Kind, Message, Phase, Transcript};
use crate::{
    settings::contrast_ratio,
    style::{CHEVRON, COPY, DOWN, Theme, col, icon, row, text},
    workspace::Workspace,
};

const PREVIEW: usize = 1600;

fn dialogue(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Main | Kind::Child | Kind::User | Kind::Assistant
    )
}

fn source(ui: &Workspace, kind: Kind) -> &'static str {
    match kind {
        Kind::Main => ui.t("主 Agent", "Main Agent"),
        Kind::Child => ui.t("子 Agent", "Subagent"),
        Kind::User => ui.t("用户", "User"),
        Kind::Assistant => ui.t("助手", "Assistant"),
        Kind::System => ui.t("系统", "System"),
        Kind::Context => ui.t("继承上下文", "Inherited context"),
        Kind::Tool => ui.t("工具调用", "Tool call"),
        Kind::Result => ui.t("工具结果", "Tool result"),
        Kind::Thinking => ui.t("思考", "Reasoning"),
        Kind::Encrypted => ui.t("加密内容", "Encrypted"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Entry {
    key: u64,
    index: usize,
    // 非零代表连续执行记录的折叠标题；展开后每条记录仍独立参与虚拟列表。
    details: usize,
}

fn entries(messages: &[Message], records: bool, open: &HashSet<u64>) -> Vec<Entry> {
    // 消息可能从头部被裁掉，不能让原下标的展开状态落在下一条消息上。
    let mut seen = HashMap::<u64, usize>::new();
    let keys: Vec<_> = messages
        .iter()
        .map(|message| {
            let mut hash = DefaultHasher::new();
            (
                message.kind as u8,
                message.phase.map(|phase| phase as u8),
                &message.time,
                &message.text,
            )
                .hash(&mut hash);
            let count = seen.entry(hash.finish()).or_default();
            count.hash(&mut hash);
            *count += 1;
            hash.finish()
        })
        .collect();

    let mut output = Vec::with_capacity(messages.len());
    let mut start = 0;
    while start < messages.len() {
        let mut end = start + 1;
        if !records && !dialogue(messages[start].kind) {
            while end < messages.len() && !dialogue(messages[end].kind) {
                end += 1;
            }
            let key = keys[start];
            output.push(Entry {
                key,
                index: start,
                details: end - start,
            });
            if !open.contains(&key) {
                start = end;
                continue;
            }
        }
        output.extend((start..end).map(|index| Entry {
            key: keys[index],
            index,
            details: 0,
        }));
        start = end;
    }
    output
}

#[derive(Default)]
pub(super) struct Conversation {
    records: bool,
    open: HashSet<u64>,
    expanded: HashSet<u64>,
    scroll: OnceCell<ListState>,
    rows: OnceCell<Rc<[Entry]>>,
    anchor: Option<(Entry, Pixels)>,
}

impl Conversation {
    pub(super) fn reading_earlier(&self) -> bool {
        self.scroll
            .get()
            .is_some_and(|list| !list.is_following_tail())
    }

    pub(super) fn park(&mut self) {
        self.appended();
        self.scroll.take();
    }

    fn contains(&self, entry: Entry) -> bool {
        self.rows.get().is_some_and(|rows| rows.contains(&entry))
    }

    pub(super) fn appended(&mut self) {
        let Some(rows) = self.rows.take() else { return };
        self.anchor = self.scroll.get().and_then(|scroll| {
            if scroll.is_following_tail() {
                return None;
            }
            let top = scroll.logical_scroll_top();
            rows.get(top.item_ix)
                .map(|entry| (*entry, top.offset_in_item))
        });
        // 长时间追踪时只保留上一批仍可见的键。
        if !self.open.is_empty() || !self.expanded.is_empty() {
            let live: HashSet<_> = rows.iter().map(|row| row.key).collect();
            self.open.retain(|key| live.contains(key));
            self.expanded.retain(|key| live.contains(key));
        }
    }

    fn toggle(&mut self, entry: Entry) {
        if let Some(scroll) = self.scroll.get() {
            scroll.pause_following_tail();
        }
        self.appended();
        // 压缩长消息后旧的像素偏移可能比整条气泡还高。
        if let Some((anchor, offset)) = &mut self.anchor
            && *anchor == entry
            && self.expanded.contains(&entry.key)
        {
            *offset = px(0.);
        }
        let set = if entry.details > 0 {
            &mut self.open
        } else {
            &mut self.expanded
        };
        if !set.remove(&entry.key) {
            set.insert(entry.key);
        }
    }

    fn layout(&self, messages: &[Message]) -> (ListState, Rc<[Entry]>) {
        let scroll = self
            .scroll
            .get_or_init(|| ListState::new(0, ListAlignment::Top, px(100.)));
        let rows = self.rows.get_or_init(|| {
            let rows = entries(messages, self.records, &self.open);
            // 未测量的尾行也需要占位，否则翻阅中追加会误判为已在底部。
            scroll.reset_with_uniform_height(rows.len(), px(84.));
            // 切回任务时会重建列表。先启用追尾，再恢复锚点，让滚回底部后仍能继续跟随。
            scroll.set_follow_mode(FollowMode::Tail);
            if let Some((anchor, offset)) = self.anchor {
                let same = rows.iter().position(|row| {
                    row.key == anchor.key && (row.details > 0) == (anchor.details > 0)
                });
                let related = || rows.iter().position(|row| row.key == anchor.key);
                scroll.scroll_to(ListOffset {
                    item_ix: same.or_else(related).unwrap_or(0),
                    offset_in_item: same.map_or(px(0.), |_| offset),
                });
            }
            rows.into()
        });
        (scroll.clone(), rows.clone())
    }
}

// 透明层在终端背景上混合，应用深浅色和终端配色可相互独立。
fn blend(base: u32, tint: u32, opacity: f32) -> u32 {
    u32::from(rgb(base).blend(rgb(tint).alpha(opacity))) >> 8
}

// 终端允许单独指定前景和背景；仅为此只读视图选择兜底文字色，不修改用户设置。
fn readable(background: u32, preferred: u32) -> u32 {
    if contrast_ratio(background, preferred) >= 4.5 {
        preferred
    } else if contrast_ratio(background, 0xffffff) > contrast_ratio(background, 0) {
        0xffffff
    } else {
        0x000000
    }
}

fn preview_end(content: &str) -> Option<usize> {
    content.char_indices().nth(PREVIEW).map(|(ix, _)| ix)
}

impl Workspace {
    pub(super) fn conversation(
        &self,
        owner: u64,
        state: &Conversation,
        transcript: &Transcript,
        mut p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.prefs.appearance.terminal_palette(self.prefs.light);
        p.bg = palette.background;
        p.text = readable(p.bg, palette.foreground);
        p.sub = blend(p.bg, p.text, 0.78);
        p.muted = blend(p.bg, p.text, 0.67);
        p.line = blend(p.bg, p.text, 0.15);
        p.panel = blend(p.bg, p.text, 0.05);
        p.hover = blend(p.bg, p.text, 0.11);
        p.green = blend(p.text, 0x5ba78c, 0.52);
        p.active = blend(p.bg, 0x5ba78c, 0.12);

        let (scroll, rows) = state.layout(&transcript.messages);
        let mut modes = row()
            .gap(px(4.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(p.line));
        for (records, title) in [
            (false, self.t("对话", "Conversation")),
            (true, self.t("执行记录", "Execution records")),
        ] {
            let selected = state.records == records;
            modes = modes.child(
                text(title, 12.5, if selected { p.text } else { p.muted })
                    .id(("agent-mode", records as usize))
                    .min_w_0()
                    .truncate()
                    .px(px(9.))
                    .py(px(7.))
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(rgb(if selected { 0x5ba78c } else { p.bg }))
                    .hover(move |style| style.bg(rgb(p.panel)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        let Some(pane) = ui.agents.panes.get_mut(&owner) else {
                            return;
                        };
                        let state = &mut pane.conversation;
                        if state.records != records {
                            state.appended();
                            state.records = records;
                            cx.notify();
                        }
                    })),
            );
        }
        if !scroll.is_following_tail() {
            modes = modes.child(div().flex_1()).child(
                p.icon_button("agent-jump-end", DOWN)
                    .tooltip(p.tip(self.t("跳至最新消息", "Jump to latest")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(pane) = ui.agents.panes.get(&owner)
                            && let Some(list) = pane.conversation.scroll.get()
                        {
                            list.set_follow_mode(FollowMode::Tail);
                            cx.notify();
                        }
                    })),
            );
        }

        let mut view = col()
            .bg(rgb(p.bg))
            .text_color(rgb(p.text))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .px(px(10.))
            .whitespace_normal()
            .child(modes);
        if transcript.truncated {
            view = view.child(
                text(
                    self.t(
                        "仅显示部分转录，原始日志未修改。",
                        "Partial transcript. Original log unchanged.",
                    ),
                    11.,
                    p.muted,
                )
                .py(px(4.))
                .text_center()
                .flex_none(),
            );
        }
        if transcript.messages.is_empty()
            || (!state.records
                && !transcript
                    .messages
                    .iter()
                    .any(|message| dialogue(message.kind)))
        {
            let hint = if transcript.messages.is_empty() {
                self.t("等待子 Agent 输出…", "Waiting for subagent output…")
            } else {
                self.t(
                    "暂无对话内容，可展开执行详情查看记录。",
                    "No conversation yet. Expand execution details to inspect records.",
                )
            };
            view = view.child(text(hint, 12., p.muted).py(px(9.)).flex_none());
        }
        view.child(
            list(
                scroll,
                cx.processor(move |ui, index: usize, _, cx| {
                    let Some(entry) = rows.get(index).copied() else {
                        return div().into_any_element();
                    };
                    ui.agent_entry(owner, entry, p, cx).into_any_element()
                }),
            )
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .py(px(5.)),
        )
    }

    fn toggle_entry(&mut self, owner: u64, entry: Entry, cx: &mut Context<Self>) {
        if let Some(pane) = self.agents.panes.get_mut(&owner)
            && pane.conversation.contains(entry)
        {
            pane.conversation.toggle(entry);
            cx.notify();
        }
    }

    fn agent_entry(&self, owner: u64, entry: Entry, p: Theme, cx: &Context<Self>) -> Div {
        let Some(pane) = self.agents.panes.get(&owner) else {
            return div();
        };
        let Some((_, transcript)) = &pane.snapshot else {
            return div();
        };
        let messages = &transcript.messages;
        if entry.details == 0 {
            let Some(message) = messages.get(entry.index) else {
                return div();
            };
            let expanded = pane.conversation.expanded.contains(&entry.key);
            return self.agent_bubble(owner, message, entry, expanded, p, cx);
        }
        let Some(group) = messages.get(entry.index..entry.index + entry.details) else {
            return div();
        };
        let mut names = Vec::new();
        for message in group {
            let name = source(self, message.kind);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let open = pane.conversation.open.contains(&entry.key);
        let label = format!(
            "{} · {}",
            self.t("执行详情", "Execution details"),
            group.len()
        );
        col().w_full().py(px(3.)).child(
            row()
                .id(("agent-details", entry.key as usize))
                .cursor_pointer()
                .min_w_0()
                .py(px(5.))
                .gap(px(5.))
                .rounded_md()
                .hover(move |style| style.bg(rgb(p.panel)))
                .child(icon(if open { DOWN } else { CHEVRON }, 13., p.sub).flex_none())
                .child(text(label, 11.5, p.sub).flex_none())
                .child(text(names.join(" / "), 11., p.muted).min_w_0().truncate())
                .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_entry(owner, entry, cx))),
        )
    }

    fn agent_bubble(
        &self,
        owner: u64,
        message: &Message,
        entry: Entry,
        expanded: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let right = matches!(message.kind, Kind::Main | Kind::User);
        let encrypted = message.kind == Kind::Encrypted;
        let chat = dialogue(message.kind);
        let mut meta = row()
            .gap(px(6.))
            .flex_wrap()
            .min_w_0()
            .when(right, |el| el.justify_end())
            .child(
                text(
                    source(self, message.kind),
                    11.5,
                    if right { p.green } else { p.sub },
                )
                .font_weight(FontWeight::MEDIUM),
            );
        if chat && let Some(phase) = message.phase {
            let label = match phase {
                Phase::Progress => self.t("进展", "Progress"),
                Phase::Final => self.t("最终答复", "Final answer"),
            };
            meta = meta.child(
                text(label, 10.5, p.sub)
                    .border_1()
                    .border_color(rgb(p.line))
                    .rounded_sm()
                    .px(px(4.)),
            );
        }
        if !message.time.is_empty() {
            meta = meta.child(text(&message.time, 11., p.muted));
        }
        if !encrypted && !message.text.is_empty() {
            meta = meta.child(
                p.icon_button(("agent-copy", entry.key as usize), COPY)
                    .size(px(21.))
                    .invisible()
                    .group_hover("agent-bubble", |style| style.visible())
                    .tooltip(p.tip(self.t("复制消息", "Copy message")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        // 日志可能已前裁；不要复制同一位置的新内容。
                        if let Some(pane) = ui.agents.panes.get(&owner)
                            && pane.conversation.contains(entry)
                            && let Some((_, transcript)) = &pane.snapshot
                            && let Some(message) = transcript.messages.get(entry.index)
                            && message.kind != Kind::Encrypted
                        {
                            cx.write_to_clipboard(ClipboardItem::new_string(message.text.clone()));
                            ui.show(ui.t("消息已复制", "Message copied"), cx);
                        }
                    })),
            );
        }

        let mut bubble = col()
            .min_w_0()
            .px(px(11.))
            .py(px(8.))
            .gap(px(6.))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .when(right, |el| {
                el.rounded_tr(px(3.))
                    .bg(rgb(p.active))
                    .border_color(rgb(0x5ba78c).alpha(0.30))
            })
            .when(!right, |el| el.rounded_tl(px(3.)));
        if encrypted {
            bubble = bubble.child(text(
                self.t(
                    "消息正文已加密，无法从本地转录读取。",
                    "Encrypted content cannot be read from this local transcript.",
                ),
                12.,
                p.muted,
            ));
        } else {
            let end = preview_end(&message.text);
            let mut body = message.text.as_str();
            let preview;
            if !expanded && let Some(end) = end {
                preview = format!("{}…", &body[..end]);
                body = &preview;
            }
            let mono = self.prefs.appearance.mono_font();
            if chat {
                bubble = bubble.children(markdown(body, mono, p, 13.));
            } else {
                bubble = bubble.child(
                    text(body, 12., p.text)
                        .line_height(px(19.))
                        .font_family(mono.to_owned()),
                );
            }
            if end.is_some() {
                let label = if expanded {
                    self.t("收起原文", "Collapse")
                } else {
                    self.t("展开原文", "Show full text")
                };
                bubble = bubble.child(
                    text(label, 11.5, p.sub)
                        .id(("agent-expand", entry.key as usize))
                        .py(px(3.))
                        .self_start()
                        .cursor_pointer()
                        .hover(move |style| style.text_color(rgb(p.green)))
                        .on_click(
                            cx.listener(move |ui, _, _, cx| ui.toggle_entry(owner, entry, cx)),
                        ),
                );
            }
        }
        col().w_full().py(px(7.)).min_w_0().child(
            col()
                .id(("agent-message", entry.key as usize))
                .group("agent-bubble")
                .min_w_0()
                .max_w(relative(if chat { 0.94 } else { 1.0 }))
                .when(right, |el| el.self_end())
                .when(!right, |el| el.self_start())
                .gap(px(4.))
                .child(meta)
                .child(bubble),
        )
    }
}

// 只对可见对话做轻量排版；工具输出按原文显示，不加载图片或执行链接。
pub(crate) fn markdown(body: &str, mono: &str, p: Theme, font_size: f32) -> Vec<Div> {
    markdown_with_search(body, mono, p, font_size, &|_| Vec::new())
}

type Marks = Vec<(std::ops::Range<usize>, HighlightStyle)>;

pub(crate) fn markdown_with_search(
    body: &str,
    mono: &str,
    p: Theme,
    font_size: f32,
    marks: &dyn Fn(&str) -> Marks,
) -> Vec<Div> {
    let mut blocks = Vec::new();
    let mut start = 0;
    let mut cursor = 0;
    let mut language = None;
    for line in body.split_inclusive('\n') {
        if blocks.len() >= 48 {
            break;
        }
        if language.is_none()
            && let Some((hashes, heading)) = line.split_once(' ')
            && (1..=6).contains(&hashes.len())
            && hashes.bytes().all(|b| b == b'#')
            && !heading.trim().is_empty()
        {
            let part = body[start..cursor].trim_end();
            if !part.is_empty() {
                blocks.push(block(part, None, mono, p, font_size, marks));
            }
            let size = font_size
                * match hashes.len() {
                    1 => 1.45,
                    2 => 1.3,
                    _ => 1.12,
                };
            blocks.push(
                block(heading.trim(), None, mono, p, size, marks).font_weight(FontWeight::SEMIBOLD),
            );
            cursor += line.len();
            start = cursor;
            continue;
        }
        if let Some(info) = line.trim().strip_prefix("```")
            && (language.is_none() || info.is_empty())
            && info.trim().len() <= 40
            && !info.contains('`')
        {
            let part = body[start..cursor]
                .strip_suffix('\n')
                .unwrap_or(&body[start..cursor]);
            if !part.is_empty() {
                blocks.push(block(part, language, mono, p, font_size, marks));
            }
            language = if language.is_some() {
                None
            } else {
                Some(info.trim())
            };
            start = cursor + line.len();
        }
        cursor += line.len();
    }
    if start < body.len() {
        blocks.push(block(&body[start..], language, mono, p, font_size, marks));
    }
    if blocks.is_empty() && !body.is_empty() {
        blocks.push(block(body, None, mono, p, font_size, marks));
    }
    blocks
}

fn block(
    body: &str,
    language: Option<&str>,
    mono: &str,
    p: Theme,
    font_size: f32,
    marks: &dyn Fn(&str) -> Marks,
) -> Div {
    if let Some(language) = language {
        return col()
            .min_w_0()
            .p(px(8.))
            .bg(rgb(p.bg))
            .rounded_md()
            .gap(px(4.))
            .when(!language.is_empty(), |el| {
                el.child(text(language, 10.5, p.muted).truncate())
            })
            .child(
                div()
                    .min_w_0()
                    .text_size(px(font_size - 1.))
                    .text_color(rgb(p.text))
                    .font_family(mono.to_owned())
                    .line_height(px(font_size * 1.5))
                    .child(StyledText::new(body.to_owned()).with_highlights(marks(body))),
            );
    }

    let mut plain = String::with_capacity(body.len());
    let mut highlights = Vec::new();
    let mut fonts = Vec::new();
    for line in body.split_inclusive('\n') {
        let mut rest =
            if let Some(text) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                plain.push_str("•  ");
                text
            } else if let Some(text) = line.strip_prefix("> ") {
                plain.push_str("▎ ");
                text
            } else {
                line
            };
        while highlights.len() < 128 {
            let Some(pos) = rest.find(['*', '`']) else {
                break;
            };
            let (head, tail) = rest.split_at(pos);
            plain.push_str(head);
            let code = tail.starts_with('`');
            let mark = if code { "`" } else { "**" };
            if let Some((inner, after)) = tail.strip_prefix(mark).and_then(|s| s.split_once(mark))
                && !inner.is_empty()
            {
                let start = plain.len();
                plain.push_str(inner);
                let range = start..plain.len();
                let mut style = HighlightStyle::default();
                if code {
                    style.background_color = Some(rgb(p.hover).into());
                    fonts.push((range.clone(), mono.to_owned().into()));
                } else {
                    style.font_weight = Some(FontWeight::SEMIBOLD);
                }
                highlights.push((range, style));
                rest = after;
            } else {
                plain.push_str(&tail[..1]);
                rest = &tail[1..];
            }
        }
        plain.push_str(rest);
    }
    // 搜索区间必须基于去掉排版标记后的文本，不能与行内样式直接拼接重叠区间。
    let search = marks(&plain);
    if !search.is_empty() {
        highlights = gpui::combine_highlights(highlights, search).collect();
    }
    div()
        .min_w_0()
        .text_size(px(font_size))
        .line_height(px(font_size * 1.62))
        .child(
            StyledText::new(plain)
                .with_highlights(highlights)
                .with_font_family_overrides(fonts),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(kind: Kind, text: &str) -> Message {
        Message {
            kind,
            phase: None,
            text: text.into(),
            time: "14:05:00".into(),
        }
    }

    #[test]
    fn conversation_groups_only_adjacent_details_and_keeps_open_group_on_append() {
        let mut messages = vec![
            message(Kind::Context, "setup"),
            message(Kind::Main, "check"),
            message(Kind::Tool, "read"),
            message(Kind::Result, "file"),
        ];
        let rows = entries(&messages, false, &HashSet::new());
        assert_eq!(
            rows.iter().map(|row| row.details).collect::<Vec<_>>(),
            [1, 0, 2]
        );
        let open = HashSet::from([rows[2].key]);
        messages.push(message(Kind::Encrypted, ""));
        messages.push(message(Kind::Child, "done"));
        let rows = entries(&messages, false, &open);
        assert_eq!(rows[2].details, 3);
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[5].index, 4);
        assert_eq!(rows[6].index, 5);
        let all = entries(&messages, true, &open);
        assert_eq!(all.len(), messages.len());
        assert!(all.iter().all(|row| row.details == 0));
    }

    #[test]
    fn front_trim_and_repeated_messages_do_not_reuse_an_unrelated_expansion() {
        let messages = [
            message(Kind::Assistant, "first"),
            message(Kind::Assistant, "second"),
            message(Kind::Assistant, "second"),
        ];
        let before = entries(&messages, false, &HashSet::new());
        let after = entries(&messages[1..], false, &HashSet::new());
        assert_eq!(before[1].key, after[0].key);
        assert_ne!(before[0].key, after[0].key);
        assert_ne!(after[0].key, after[1].key);
    }

    #[test]
    fn append_follows_only_at_bottom_and_preserves_a_reader_after_front_trim() {
        let mut messages = vec![
            message(Kind::Main, "first"),
            message(Kind::Child, "second"),
            message(Kind::Child, "third"),
        ];
        let mut view = Conversation::default();
        let (list, _) = view.layout(&messages);
        assert!(list.is_following_tail());
        list.scroll_to(ListOffset {
            item_ix: 1,
            offset_in_item: px(12.),
        });
        messages.remove(0);
        messages.push(message(Kind::Main, "fourth"));
        view.appended();
        let (list, _) = view.layout(&messages);
        assert!(!list.is_following_tail());
        assert_eq!(list.logical_scroll_top().item_ix, 0);
        assert_eq!(list.logical_scroll_top().offset_in_item, px(12.));
        list.set_follow_mode(FollowMode::Tail);
        messages.push(message(Kind::Child, "fifth"));
        view.appended();
        let (list, _) = view.layout(&messages);
        assert!(list.is_following_tail());
        assert_eq!(list.item_count(), 4);
    }

    #[test]
    fn switching_tasks_keeps_each_anchor_and_does_not_move_another_reader() {
        use crate::subagents::{Pane, Source, Tool};
        use std::time::{Duration, Instant};

        let source = Source {
            tool: Tool::Codex,
            root: Default::default(),
            cwd: Default::default(),
            parent: "parent".into(),
            file: Default::default(),
        };
        let mut pane = Pane::new(source, false);
        let mut other = Conversation::default();
        let mut messages = vec![
            message(Kind::Main, "first"),
            message(Kind::Child, "second"),
            message(Kind::Child, "third"),
        ];
        let (tail, _) = other.layout(&messages);
        pane.switch(Some("a".into()));
        pane.conversation.records = true;
        let (reader, rows) = pane.conversation.layout(&messages);
        pane.conversation.expanded.insert(rows[1].key);
        reader.scroll_to(ListOffset {
            item_ix: 1,
            offset_in_item: px(13.),
        });
        let now = Instant::now();
        pane.open = true;
        pane.closing = Some(now);
        assert!(!pane.close_if_due(now + Duration::from_secs(5), Some(Duration::from_secs(1))));
        assert!(pane.open && pane.closing.is_none());

        pane.switch(Some("b".into()));
        assert!(!pane.conversation.records && pane.conversation.expanded.is_empty());
        assert!(pane.conversation.layout(&messages).0.is_following_tail());
        assert!(pane.saved["a"].scroll.get().is_none());
        messages.remove(0);
        messages.push(message(Kind::Child, "fourth"));
        other.appended();
        other.layout(&messages);
        assert!(tail.is_following_tail());

        pane.switch(Some("a".into()));
        let (restored, rows) = pane.conversation.layout(&messages);
        assert!(pane.conversation.records && pane.conversation.expanded.contains(&rows[0].key));
        assert!(!restored.is_following_tail());
        assert_eq!(restored.logical_scroll_top().item_ix, 0);
        assert_eq!(restored.logical_scroll_top().offset_in_item, px(13.));
        pane.hide();
        assert!(pane.saved.is_empty() && !pane.conversation.reading_earlier());
    }

    #[test]
    fn unreadable_terminal_overrides_do_not_hide_chat_text() {
        assert_eq!(readable(0xfefefe, 0xffffff), 0x000000);
        assert_eq!(readable(0x181a1b, 0x121716), 0xffffff);
        assert_eq!(readable(0xffffff, 0x334455), 0x334455);
    }

    #[test]
    fn headings_do_not_split_code_or_hide_trailing_text() {
        let p = Theme::new(false);
        let body = "# 标题\n- 内容\n```sh\n# 注释\necho ok\n```\n## 结果\n> 完成";
        assert_eq!(markdown(body, "Consolas", p, 13.).len(), 5);
    }

    #[test]
    fn code_fences_do_not_hide_an_incomplete_streamed_message() {
        let p = Theme::new(false);
        assert_eq!(markdown("```rust", "Consolas", p, 13.).len(), 1);
        assert_eq!(
            markdown(
                "前言\n```rust\nlet a = 1;\n```\n**完毕**",
                "Consolas",
                p,
                13.
            )
            .len(),
            3
        );
    }

    #[test]
    fn preview_keeps_complete_unicode_characters() {
        let mut body = "中".repeat(PREVIEW);
        assert_eq!(preview_end(&body), None);
        body.push('🦀');
        assert_eq!(&body[preview_end(&body).unwrap()..], "🦀");
    }
}
