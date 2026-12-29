//! 对话视图的输入框。文字由 GPUI 排版换行，光标、点选与输入法都取自同一份排版结果。
use super::{Choosing, View};
use crate::{files::text_buffer::Buffer, model::Tool, style::*, workspace::Workspace};
use gpui::{
    Bounds, ClipboardItem, Context, ElementInputHandler, HighlightStyle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollHandle, StatefulInteractiveElement,
    StyledText, TextLayout, UnderlineStyle, canvas, div, fill, point, prelude::*, px, rgb, size,
};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    path::Path,
    rc::Rc,
};
use unicode_segmentation::UnicodeSegmentation;

const MAX_HISTORY: usize = 100;
const MAX_FILES: usize = 64;

struct Attachment {
    /// 输入框里显示的占位，如「[图片 1]」。
    token: String,
    /// 发送时换成的 CLI 写法。
    reference: String,
}

pub(super) struct Composer {
    pub(super) buffer: Buffer,
    layout: Rc<RefCell<Option<TextLayout>>>,
    scroll: ScrollHandle,
    revealed: Rc<Cell<usize>>,
    files: Vec<Attachment>,
    images: usize,
    /// CLI 自己记下的，排在本次发送的前面。
    past: Vec<String>,
    history: Vec<String>,
    browsing: Option<usize>,
    draft: String,
}

impl Default for Composer {
    fn default() -> Self {
        Self {
            buffer: Buffer::document(""),
            layout: Rc::default(),
            scroll: ScrollHandle::new(),
            revealed: Rc::default(),
            files: Vec::new(),
            images: 0,
            past: Vec::new(),
            history: Vec::new(),
            browsing: None,
            draft: String::new(),
        }
    }
}

/// CLI 里引用本机文件的写法：Codex 用路径，Claude Code 用 `@`，项目内写相对路径；
/// Antigravity CLI 不认 `@` 与单引号，路径放在双引号里。
fn reference(
    tool: Tool,
    path: &Path,
    project: &Path,
    place: Option<&crate::wsl::Place>,
) -> Option<String> {
    let inside = path
        .strip_prefix(project)
        .ok()
        .filter(|rest| tool == Tool::Claude && !rest.as_os_str().is_empty());
    let raw = match (inside, place) {
        (Some(rest), _) => rest.to_str()?.replace('\\', "/"),
        (None, Some(place)) => place.translate(path)?,
        (None, None) => path.to_str()?.to_owned(),
    };
    if raw.is_empty() || raw.contains('"') || raw.chars().any(char::is_control) {
        return None;
    }
    let spaced = raw.chars().any(char::is_whitespace);
    Some(match (tool, spaced) {
        (Tool::Agy, _) => format!("\"{raw}\""),
        (Tool::Claude, true) => format!("@\"{raw}\""),
        (Tool::Claude, false) => format!("@{raw}"),
        (_, true) if !raw.contains('\'') => format!("'{raw}'"),
        _ => raw,
    })
}

impl Composer {
    pub(super) fn text(&self) -> &str {
        &self.buffer.text
    }

    pub(super) fn blank(&self) -> bool {
        self.text().trim().is_empty()
    }

    pub(super) fn insert(&mut self, text: &str) -> bool {
        self.browsing = None;
        self.buffer.edit(text).is_ok()
    }

    fn set(&mut self, text: &str) {
        self.buffer.select_all();
        let _ = self.buffer.edit(text);
    }

    /// 取出要发给 CLI 的文字并清空输入框。
    pub(super) fn take(&mut self) -> String {
        let text = self.text().trim().to_owned();
        if self.history.last() != Some(&text) {
            self.history.push(text.clone());
            let excess = self.history.len().saturating_sub(MAX_HISTORY);
            self.history.drain(..excess);
        }
        self.browsing = None;
        self.buffer = Buffer::document("");
        self.expand(&text)
    }

    /// 发送失败或移回编辑：放回输入框，已经在写的内容留在后面。
    pub(super) fn restore(&mut self, text: String) {
        let mut text = self.compact(&text);
        if !self.blank() {
            text.push('\n');
            text.push_str(self.text());
        }
        self.browsing = None;
        self.set(&text);
    }

    pub(super) fn attach(&mut self, name: Option<&str>, reference: String) {
        let token = match name {
            Some(name) => {
                let name: String = name.chars().filter(|c| !"[]".contains(*c)).collect();
                format!("[{name}]")
            }
            None => {
                self.images += 1;
                format!("[Image {}]", self.images)
            }
        };
        self.files.retain(|file| file.token != token);
        self.files.push(Attachment {
            token: token.clone(),
            reference,
        });
        let excess = self.files.len().saturating_sub(MAX_FILES);
        self.files.drain(..excess);
        let before = self.text()[..self.buffer.selection().start]
            .chars()
            .next_back();
        let gap = if before.is_some_and(|c| !c.is_whitespace()) {
            " "
        } else {
            ""
        };
        self.insert(&format!("{gap}{token} "));
    }

    fn tokens(&self, text: &str) -> Vec<(Range<usize>, &Attachment)> {
        let mut found: Vec<_> = self
            .files
            .iter()
            .flat_map(|file| {
                text.match_indices(&file.token)
                    .map(move |(at, s)| (at..at + s.len(), file))
            })
            .collect();
        found.sort_by_key(|(range, _)| range.start);
        found.dedup_by(|b, a| b.0.start < a.0.end);
        found
    }

    /// 引用前后都要有空格：Claude Code 只认独立的 `@`，末尾的空格还会收起路径补全。
    fn expand(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for (range, file) in self.tokens(text) {
            out.push_str(&text[at..range.start]);
            if out.chars().next_back().is_some_and(|c| !c.is_whitespace()) {
                out.push(' ');
            }
            out.push_str(&file.reference);
            at = range.end;
            if !text[at..].starts_with(char::is_whitespace) {
                out.push(' ');
            }
        }
        out.push_str(&text[at..]);
        let word = out.rsplit(char::is_whitespace).next();
        if word.is_some_and(|word| word.starts_with('@')) {
            out.push(' ');
        }
        out
    }

    /// 把引用换回占位，用于显示。
    pub(super) fn compact(&self, text: &str) -> String {
        self.files.iter().fold(text.to_owned(), |text, file| {
            text.replace(&file.reference, &file.token)
        })
    }

    /// 换上重新读到的历史。正在翻看时不换，免得位置错乱。
    pub(super) fn remember(&mut self, past: Vec<String>) {
        if self.browsing.is_none() {
            self.history.retain(|text| !past.contains(text));
            self.past = past;
        }
    }

    pub(super) fn forgetful(&self) -> bool {
        self.past.is_empty() && self.history.is_empty()
    }

    fn browse(&mut self, older: bool) -> bool {
        let count = self.past.len() + self.history.len();
        let next = match (self.browsing, older) {
            (None, true) => count.checked_sub(1),
            (None, false) => return false,
            (Some(at), true) => Some(at.saturating_sub(1)),
            (Some(at), false) => Some(at + 1),
        };
        let Some(next) = next else { return false };
        if self.browsing.is_none() {
            self.draft = self.text().to_owned();
        }
        let text = match self.past.iter().chain(&self.history).nth(next) {
            Some(text) => text.clone(),
            None => std::mem::take(&mut self.draft),
        };
        self.set(&text);
        self.browsing = (next < count).then_some(next);
        true
    }

    /// 按显示出来的行上下移动，软换行也算一行；已在首行或末行时返回 None。
    fn vertical(&self, up: bool) -> Option<usize> {
        let layout = self.layout.borrow();
        let layout = layout.as_ref()?;
        let height = layout.line_height();
        let bounds = layout.bounds();
        let at = layout.position_for_index(self.buffer.caret)?;
        let y = if up { at.y - height } else { at.y + height } + height / 2.;
        if y < bounds.top() || y > bounds.bottom() {
            return None;
        }
        let (Ok(index) | Err(index)) = layout.index_for_position(point(at.x, y));
        Some(self.nearest(index))
    }

    fn nearest(&self, index: usize) -> usize {
        self.text()
            .floor_char_boundary(index.min(self.text().len()))
    }

    fn at(&self, position: Point<Pixels>) -> usize {
        if self.text().is_empty() {
            return 0;
        }
        let layout = self.layout.borrow();
        let Some(layout) = layout.as_ref() else {
            return self.buffer.caret;
        };
        let (Ok(index) | Err(index)) = layout.index_for_position(position);
        self.nearest(index)
    }

    fn word(&self, left: bool) -> usize {
        let caret = self.buffer.caret;
        let text = self.text();
        if left {
            text[..caret]
                .split_word_bound_indices()
                .rev()
                .find(|(_, s)| !s.trim().is_empty())
                .map_or(0, |(i, _)| i)
        } else {
            text[caret..]
                .split_word_bound_indices()
                .find(|(_, s)| !s.trim().is_empty())
                .map_or(text.len(), |(i, s)| caret + i + s.len())
        }
    }

    /// 编辑键。返回 false 表示这个键与输入框无关。
    fn key(&mut self, name: &str, ctrl: bool, shift: bool, cx: &mut Context<Workspace>) -> bool {
        match name {
            "a" if ctrl => self.buffer.select_all(),
            "c" | "x" if ctrl => {
                let range = self.buffer.selection();
                if !range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.text()[range].to_owned()));
                    if name == "x" {
                        self.insert("");
                    }
                }
            }
            "z" | "y" if ctrl => self.buffer.history(name == "y" || shift),
            "backspace" | "delete" => {
                if self.buffer.selection().is_empty() {
                    let left = name == "backspace";
                    if ctrl {
                        let at = self.word(left);
                        self.buffer.jump(at, true);
                    } else if let Some(range) = self.token_beside(left) {
                        // 附件占位整个删掉，不留半截。
                        self.buffer.anchor = range.start;
                        self.buffer.caret = range.end;
                    } else {
                        self.buffer
                            .navigate(if left { "left" } else { "right" }, true, false);
                    }
                }
                self.insert("");
            }
            "left" | "right" if ctrl => {
                let at = self.word(name == "left");
                self.buffer.jump(at, shift);
            }
            // 翻出来的内容还没动过时，多行也一下换一条，与终端里一样。
            "up" | "down" if !shift && self.browsing.is_some() && self.edge() => {
                self.browse(name == "up");
            }
            "up" | "down" => match self.vertical(name == "up") {
                Some(at) => self.buffer.jump(at, shift),
                None if shift => {
                    let at = if name == "up" { 0 } else { self.text().len() };
                    self.buffer.jump(at, true);
                }
                None => {
                    self.browse(name == "up");
                }
            },
            "left" | "right" | "home" | "end" => self.buffer.navigate(name, shift, ctrl),
            _ => return false,
        }
        true
    }

    fn edge(&self) -> bool {
        let caret = self.buffer.caret;
        self.buffer.selection().is_empty() && (caret == 0 || caret == self.text().len())
    }

    fn token_beside(&self, left: bool) -> Option<Range<usize>> {
        let caret = self.buffer.caret;
        self.tokens(self.text())
            .into_iter()
            .map(|(range, _)| range)
            .find(|range| if left { range.end } else { range.start } == caret)
    }
}

impl Workspace {
    /// 输入目标正是对话视图时返回标签。
    fn chat_target(&self) -> Option<u64> {
        self.active().filter(|id| self.chat_shown(*id))
    }

    pub(crate) fn chat_insert(&mut self, text: &str) -> bool {
        let Some(id) = self.chat_target() else {
            return false;
        };
        // 回车由按键处理；这里只接收输入法与字符。
        let text: String = text
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect();
        if let Some(view) = self.chat_mut(id) {
            view.composer.insert(&text);
        }
        true
    }

    pub(crate) fn chat_paste_text(&mut self, id: u64, text: &str, cx: &mut Context<Self>) {
        let text: String = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect();
        let accepted = self
            .chat_mut(id)
            .is_some_and(|view| view.composer.insert(&text));
        if !accepted {
            self.show(
                self.t(
                    "未粘贴：输入框最多 512 KiB",
                    "Not pasted: the message box holds up to 512 KiB",
                ),
                cx,
            );
        }
        cx.notify();
    }

    /// 图片显示成编号，其他文件显示名称；发送时换成 CLI 能读的写法。
    pub(crate) fn chat_attach(&mut self, id: u64, path: &Path, image: bool) -> bool {
        let Some(tab) = self.tab(id) else {
            return false;
        };
        let Some(session) = tab.session() else {
            return false;
        };
        let Some(reference) = reference(tab.tool, path, &session.cwd, session.wsl.as_ref()) else {
            return false;
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let Some(view) = self.chat_mut(id) else {
            return false;
        };
        view.composer
            .attach(name.as_deref().filter(|_| !image), reference);
        true
    }

    /// 返回 true 表示按键已由对话视图处理，不再交给快捷键或终端。
    pub(crate) fn chat_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.chat_target() else {
            return false;
        };
        let key = &event.keystroke;
        let m = key.modifiers;
        let name = key.key.as_str();
        let plain = !m.control && !m.alt && !m.shift;
        if plain && !event.is_held && self.chat_dial_key(id, name, cx) {
            return true;
        }
        let Some(view) = self.chat_mut(id) else {
            return false;
        };
        // 强度菜单画成滑杆时，左右键在各档之间移动。
        if plain
            && view.composer.blank()
            && matches!(name, "left" | "right")
            && let Some(menu) = &view.screen.menu
            && let Some(ladder) = super::dial::ladder(menu)
        {
            let at = view.pick.unwrap_or(menu.selected);
            let at = ladder.iter().position(|(index, _)| *index == at);
            let to = match (at, name) {
                (Some(at), "left") => at.saturating_sub(1),
                (Some(at), _) => (at + 1).min(ladder.len() - 1),
                (None, _) => 0,
            };
            view.pick = Some(ladder[to].0);
            cx.notify();
            return true;
        }
        let menu = view.screen.menu.as_ref().map(|menu| {
            let count = menu.choices.len();
            let at = view.pick.filter(|i| *i < count).unwrap_or(menu.selected);
            let boxed = menu.choices.get(at).is_some_and(|c| c.checked.is_some());
            (count, at, boxed, !menu.levels.is_empty())
        });
        // 有菜单且没在打字时，方向键、数字与回车用来回答。
        if let Some((count, at, boxed, live)) = menu.filter(|_| view.composer.blank())
            && !m.control
            && !m.alt
            && !m.shift
        {
            let digit = name
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=count.min(9)).contains(n));
            match name {
                // 模型面板的强度随当前项变化，要在终端里真的移过去。
                "up" if live => {
                    self.chat_pick(id, (at + count - 1) % count, Choosing::Point, cx);
                    return true;
                }
                "down" if live => {
                    self.chat_pick(id, (at + 1) % count, Choosing::Point, cx);
                    return true;
                }
                "left" | "right" if live => {
                    self.chat_press(id, if name == "left" { "left" } else { "right" }, cx);
                    return true;
                }
                "up" => view.pick = Some((at + count - 1) % count),
                "down" => view.pick = Some((at + 1) % count),
                "space" if boxed && !event.is_held => {
                    self.chat_choose(id, at, cx);
                    return true;
                }
                "enter" if !event.is_held => {
                    if boxed {
                        self.chat_finish(id, cx);
                    } else {
                        self.chat_choose(id, at, cx);
                    }
                    return true;
                }
                "escape" if !event.is_held => {
                    self.chat_press(id, "escape", cx);
                    return true;
                }
                _ if let Some(n) = digit.filter(|_| !event.is_held) => {
                    self.chat_choose(id, n - 1, cx);
                    return true;
                }
                _ => return false,
            }
            cx.notify();
            return true;
        }
        if m.alt && name != "enter" {
            return false;
        }
        // CLI 没有留下历史时，用这次会话里的提问。
        if name == "up"
            && view.composer.forgetful()
            && let Some(snapshot) = &view.snapshot
        {
            view.composer.remember(snapshot.prompts());
        }
        match name {
            // 与回车相反的那种方式：排队时插队，插队时排队。
            "enter" if m.control && !m.shift && !m.alt => {
                if !event.is_held {
                    self.chat_submit(id, true, cx);
                }
            }
            "enter" if m.shift || m.alt => {
                view.composer.insert("\n");
            }
            "j" if m.control => {
                view.composer.insert("\n");
            }
            "enter" if !event.is_held => self.chat_submit(id, false, cx),
            "enter" => {}
            "escape" if view.working && !event.is_held => self.chat_interrupt(id, cx),
            // 正在填写回答，返回选项。
            "escape" if view.screen.asking && !event.is_held => self.chat_press(id, "escape", cx),
            "escape" => {
                let caret = view.composer.buffer.caret;
                view.composer.buffer.jump(caret, false);
            }
            "tab" if m.shift && !m.control => self.chat_press(id, "shift-tab", cx),
            "tab" if !m.control => {}
            "pageup" | "pagedown" if !m.control => {
                let height = view.list.viewport_bounds().size.height * 0.85;
                view.list
                    .scroll_by(if name == "pageup" { -height } else { height });
            }
            _ => {
                if !view.composer.key(name, m.control, m.shift, cx) {
                    return false;
                }
            }
        }
        cx.notify();
        true
    }

    pub(super) fn chat_field(
        &self,
        id: u64,
        view: &View,
        hint: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let composer = &view.composer;
        let buffer = &composer.buffer;
        let active = self.chat_target() == Some(id)
            && self.find.is_none()
            && self.menu.is_none()
            && self.tree_edit.is_none();
        let preedit = if active { self.preedit.as_str() } else { "" };
        let empty = buffer.text.is_empty() && preedit.is_empty();
        let caret = buffer.caret.min(buffer.text.len());
        let display = if empty {
            hint.to_owned()
        } else {
            format!(
                "{}{preedit}{}",
                &buffer.text[..caret],
                &buffer.text[caret..]
            )
        };
        let mut marks: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        let mut selection = Vec::new();
        if preedit.is_empty() && !empty {
            marks.extend(composer.tokens(&buffer.text).into_iter().map(|(range, _)| {
                (
                    range,
                    HighlightStyle {
                        color: Some(rgb(p.accent).into()),
                        background_color: Some(rgb(p.active).into()),
                        ..Default::default()
                    },
                )
            }));
            let range = buffer.selection();
            if active && !range.is_empty() {
                selection.push((
                    range,
                    HighlightStyle {
                        color: Some(rgb(p.on_primary).into()),
                        background_color: Some(rgb(p.primary).into()),
                        ..Default::default()
                    },
                ));
            }
        } else if !preedit.is_empty() {
            marks.push((
                caret..caret + preedit.len(),
                HighlightStyle {
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(rgb(p.accent).into()),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ));
        }
        let at = if empty { 0 } else { caret + preedit.len() };
        let styled = StyledText::new(display)
            .with_highlights(gpui::combine_highlights(marks, selection).collect::<Vec<_>>());
        let layout = styled.layout().clone();
        let slot = composer.layout.clone();
        let scroll = composer.scroll.clone();
        let revealed = composer.revealed.clone();
        let entity = cx.entity();
        let input = entity.clone();
        let focus = self.focus.clone();
        let overlay = canvas(
            move |bounds, window, cx| {
                slot.replace(Some(layout.clone()));
                if !active {
                    return None;
                }
                let origin = layout.position_for_index(at).unwrap_or(bounds.origin);
                let rect = Bounds::new(origin, size(px(1.5), layout.line_height()));
                entity.update(cx, |ui, _| ui.cursor = Some(rect));
                // 只在光标移动后露出它，不和滚轮抢位置。
                if revealed.replace(at) != at {
                    let shown = scroll.bounds();
                    let delta = if rect.top() < shown.top() {
                        shown.top() - rect.top()
                    } else if rect.bottom() > shown.bottom() {
                        shown.bottom() - rect.bottom()
                    } else {
                        px(0.)
                    };
                    if delta != px(0.) {
                        let offset = scroll.offset();
                        scroll.set_offset(point(offset.x, offset.y + delta));
                        window.on_next_frame(|window, _| window.refresh());
                    }
                }
                Some(rect)
            },
            move |_, rect, window, cx| {
                if let Some(rect) = rect {
                    window.paint_quad(fill(rect, rgb(p.accent)));
                    window.handle_input(&focus, ElementInputHandler::new(rect, input), cx);
                }
            },
        )
        .absolute()
        .inset_0();
        col()
            .id(("chat-field", id))
            .w_full()
            .min_w_0()
            .min_h(px(44.))
            .max_h(px(200.))
            .overflow_y_scroll()
            .track_scroll(&composer.scroll)
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, window, cx| {
                    window.focus(&ui.focus, cx);
                    ui.focus_tab(id, cx);
                    ui.preedit.clear();
                    if let Some(view) = ui.chat_mut(id) {
                        let composer = &mut view.composer;
                        let at = composer.at(e.position);
                        composer.buffer.jump(at, e.modifiers.shift);
                        match e.click_count {
                            2 => {
                                let start = composer.word(true);
                                composer.buffer.jump(start, false);
                                let end = composer.word(false);
                                composer.buffer.jump(end, true);
                            }
                            3.. => composer.buffer.select_all(),
                            _ => {}
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |ui, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left)
                    && !cx.has_active_drag()
                    && let Some(view) = ui.chat_mut(id)
                {
                    let at = view.composer.at(e.position);
                    if at != view.composer.buffer.caret {
                        view.composer.buffer.jump(at, true);
                        cx.notify();
                    }
                }
            }))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .whitespace_normal()
                    .text_size(px(14.))
                    .line_height(px(22.))
                    .text_color(rgb(if empty { p.muted } else { p.text }))
                    .child(styled)
                    .child(overlay),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachments_become_references_with_spaces_and_back() {
        let mut composer = Composer::default();
        composer.insert("看这张");
        composer.attach(None, "@\"C:/a b/1.png\"".into());
        composer.insert("和");
        composer.attach(Some("说明.md"), "@docs/说明.md".into());
        assert_eq!(composer.text(), "看这张 [Image 1] 和 [说明.md] ");
        let sent = composer.take();
        assert_eq!(sent, "看这张 @\"C:/a b/1.png\" 和 @docs/说明.md ");
        assert!(composer.blank());
        assert_eq!(composer.compact(&sent), "看这张 [Image 1] 和 [说明.md] ");
        composer.insert("新的");
        composer.restore(sent);
        assert_eq!(composer.text(), "看这张 [Image 1] 和 [说明.md] \n新的");
    }

    #[test]
    fn a_reference_follows_the_cli_and_project() {
        let project = Path::new("/work/项目");
        let inside = project.join("src/a b.rs");
        let outside = Path::new("/tmp/1.png");
        let claude = |path: &Path| reference(Tool::Claude, path, project, None);
        assert_eq!(claude(&inside).as_deref(), Some("@\"src/a b.rs\""));
        assert_eq!(claude(outside).as_deref(), Some("@/tmp/1.png"));
        let codex = |path: &Path| reference(Tool::Codex, path, project, None);
        assert_eq!(codex(outside).as_deref(), Some("/tmp/1.png"));
        assert_eq!(
            codex(&inside),
            Some(format!("'{}'", inside.to_str().unwrap()))
        );
        assert_eq!(claude(Path::new("/tmp/a\nb")), None);
        assert_eq!(claude(Path::new("/tmp/a\"b")), None);
    }

    #[test]
    fn history_returns_to_the_unsent_draft() {
        let mut composer = Composer::default();
        for text in ["一", "二", "二"] {
            composer.insert(text);
            composer.take();
        }
        assert_eq!(composer.history, ["一", "二"]);
        composer.insert("草稿");
        assert!(composer.browse(true) && composer.text() == "二");
        assert!(composer.browse(true) && composer.text() == "一");
        assert!(composer.browse(true) && composer.text() == "一");
        assert!(composer.browse(false) && composer.browse(false));
        assert_eq!(composer.text(), "草稿");
        assert!(!composer.browse(false));
    }

    #[test]
    fn earlier_messages_from_the_cli_come_before_what_was_sent_here() {
        let mut composer = Composer::default();
        assert!(composer.forgetful() && !composer.browse(true));
        composer.insert("这里发的");
        composer.take();
        composer.remember(vec!["很早".into(), "两行\n第二行".into()]);
        for text in ["这里发的", "两行\n第二行", "很早", "很早"] {
            assert!(composer.browse(true));
            assert_eq!(composer.text(), text);
        }
        // 翻看时不换列表。
        composer.remember(Vec::new());
        assert!(composer.browse(false) && composer.text() == "两行\n第二行");
        assert!(composer.edge());
        assert!(composer.browse(false) && composer.browse(false) && composer.text().is_empty());
        // CLI 已经记下这里发的那句，不重复出现。
        composer.remember(vec!["很早".into(), "这里发的".into()]);
        assert!(composer.browse(true) && composer.text() == "这里发的");
        assert!(composer.browse(true) && composer.text() == "很早");
    }

    #[test]
    fn typed_mentions_get_a_closing_space() {
        let mut composer = Composer::default();
        composer.insert("看 @src/main.rs");
        assert_eq!(composer.take(), "看 @src/main.rs ");
        composer.insert("邮件 a@b.c");
        assert_eq!(composer.take(), "邮件 a@b.c");
    }
}
