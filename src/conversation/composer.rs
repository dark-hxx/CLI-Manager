//! 对话视图的输入框。文字由 GPUI 排版换行，光标、点选与输入法都取自同一份排版结果。
use super::{Choosing, View, gallery};
use crate::{
    cli::{
        self, Cli,
        picture::{Picture, is_picture},
    },
    files::text_buffer::Buffer,
    style::*,
    workspace::Workspace,
};
use gpui::{
    Bounds, ClipboardItem, Context, ElementInputHandler, FollowMode, HighlightStyle, KeyDownEvent,
    ListOffset, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollHandle,
    StatefulInteractiveElement, StyledText, TextLayout, UnderlineStyle, canvas, div, fill, point,
    prelude::*, px, rgb, size,
};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
};
use unicode_segmentation::UnicodeSegmentation;

const MAX_HISTORY: usize = 100;
const MAX_FILES: usize = 64;
/// 一条消息最多这么长，贴上来的内容也算在内。
const MAX_TEXT: usize = 512 * 1024;
/// 翻看用的历史与不在正文里的粘贴，最多留这么多。
const MAX_KEPT: usize = 4 * 1024 * 1024;
/// 提问卡片行内输入框允许的最大字符数。
const MAX_ANSWER_CHARS: usize = 8192;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Folder,
    /// 图片，附本机位置。
    Picture(PathBuf),
    /// 贴上来的一大段文字。
    Paste,
}

/// 翻出来的一句。`pasted` 是其中贴上来的几段与它们显示的名称。
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Past {
    pub(super) text: String,
    pub(super) pasted: Vec<(String, String)>,
}

struct Attachment {
    /// 正文里的占位，如「[img00100]」。上面盖着小胶囊，用户看不到它；
    /// 全用字母数字，才不会从中间折行，长度则按小胶囊的宽度凑。
    token: String,
    /// 发送时换成的 CLI 写法；贴上来的文字就是它本身。
    reference: String,
    /// 文件名，或「已粘贴 300 行」。
    name: String,
    kind: Kind,
    size: u64,
}

impl Attachment {
    fn picture(&self) -> Option<&PathBuf> {
        match &self.kind {
            Kind::Picture(path) => Some(path),
            _ => None,
        }
    }

    fn pasted(&self) -> bool {
        self.kind == Kind::Paste
    }
}

/// 正文里的一个附件，画成小胶囊。
#[derive(Clone)]
pub(super) struct Pill {
    pub(super) range: Range<usize>,
    pub(super) token: String,
    /// 图片按先后叫「图片 1」，其他文件显示名称。
    pub(super) label: String,
    pub(super) kind: Kind,
    pub(super) picture: Option<Picture>,
    pub(super) size: u64,
}

/// 小胶囊里的文字大约多宽。
fn breadth(label: &str) -> f32 {
    let wide = |c: char| if c.is_ascii() { 6.5 } else { 12.5 };
    label.chars().map(wide).sum::<f32>().min(190.)
}

pub(super) struct Composer {
    pub(super) buffer: Buffer,
    layout: Rc<RefCell<Option<TextLayout>>>,
    scroll: ScrollHandle,
    revealed: Rc<Cell<usize>>,
    files: Vec<Attachment>,
    count: usize,
    /// CLI 自己记下的，排在本次发送的前面。
    past: Vec<Past>,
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
            count: 0,
            past: Vec::new(),
            history: Vec::new(),
            browsing: None,
            draft: String::new(),
        }
    }
}

/// CLI 里引用本机文件的写法。含引号或控制符的路径无法可靠引用。
fn reference(
    cli: &dyn Cli,
    path: &Path,
    folder: bool,
    project: &Path,
    place: Option<&crate::wsl::Place>,
) -> Option<String> {
    let inside = path
        .strip_prefix(project)
        .ok()
        .filter(|rest| cli.relative(path) && !rest.as_os_str().is_empty());
    let raw = match (inside, place) {
        // 文件夹末尾带斜杠，与 CLI 自己补全出来的一样。
        (Some(rest), _) => rest.to_str()?.replace('\\', "/") + if folder { "/" } else { "" },
        (None, Some(place)) => place.translate(path)?,
        (None, None) => path.to_str()?.to_owned(),
    };
    (!raw.is_empty() && !raw.contains('"') && !raw.chars().any(char::is_control))
        .then(|| cli.quote(raw))
}

/// 前后都不挨着别的字，才是单独的一处引用。
fn alone(text: &str, range: &Range<usize>) -> bool {
    let before = text[..range.start].chars().next_back();
    let after = text[range.end..].chars().next();
    before.is_none_or(char::is_whitespace) && after.is_none_or(char::is_whitespace)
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
        let text = self.expand(self.text().trim());
        // 贴在最前面的内容可能带缩进，只去掉末尾的空白。
        let said = text.trim_end();
        if self.history.last().is_none_or(|last| last != said) {
            self.history.push(said.to_owned());
            let mut room = MAX_KEPT;
            let kept = self.history.iter().rev().take(MAX_HISTORY);
            let kept = kept.take_while(|text| {
                let fits = text.len() <= room;
                room = room.saturating_sub(text.len());
                fits
            });
            let excess = self.history.len() - kept.count();
            self.history.drain(..excess);
        }
        self.browsing = None;
        self.buffer = Buffer::document("");
        text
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

    /// 附上一个文件，占位插在光标处。`label` 是它显示的名称，用来估计要留多宽。
    pub(super) fn attach(&mut self, label: &str, reference: String, kind: Kind, size: u64) {
        let token = self.register(label, reference, kind, size);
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

    /// 记下一个附件，返回它的占位。同一个只记一次。
    fn register(&mut self, label: &str, reference: String, kind: Kind, size: u64) -> String {
        let known = self.files.iter().find(|file| file.reference == reference);
        if let Some(file) = known {
            return file.token.clone();
        }
        self.count += 1;
        let digits = ((breadth(label) - 0.5) / 7.55).ceil().max(3.) as usize;
        let number = format!("{:03}", self.count);
        let token = format!("[img{number:0<digits$}]");
        // 太多时先忘掉不在正文里的。发出去的文字已经完整，不受影响。
        let weigh = |files: &[Attachment]| {
            let pasted = files.iter().filter(|file| file.pasted());
            pasted.map(|file| file.reference.len()).sum::<usize>()
        };
        while self.files.len() >= MAX_FILES || weigh(&self.files) > MAX_KEPT {
            let text = &self.buffer.text;
            let idle = |file: &Attachment| !text.contains(&file.token);
            let Some(at) = self.files.iter().position(idle) else {
                break;
            };
            self.files.remove(at);
        }
        self.files.push(Attachment {
            token: token.clone(),
            reference,
            name: label.to_owned(),
            kind,
            size,
        });
        token
    }

    /// 贴上一段文字。长的收成小胶囊；开头是「!」的也收，免得发出去被 CLI 当成命令执行。
    /// `label` 是小胶囊的名称。放不下时返回 false。
    pub(super) fn paste(&mut self, text: &str, label: impl Fn(&str) -> String) -> bool {
        let start = self.buffer.selection().start;
        let body = text.trim_end().trim_start_matches('\n');
        let first = self.text()[..start].trim().is_empty();
        let risky = first && body.trim_start().starts_with('!');
        if !risky && !cli::lengthy(body) {
            return self.insert(text);
        }
        if self.expand(self.text()).len() + body.len() > MAX_TEXT {
            return false;
        }
        self.attach(
            &label(body),
            body.to_owned(),
            Kind::Paste,
            body.len() as u64,
        );
        true
    }

    /// 一段贴上来的内容，供小卡预览。
    pub(super) fn pasted(&self, token: &str) -> Option<&str> {
        let mut pastes = self.files.iter().filter(|file| file.pasted());
        let file = pastes.find(|file| file.token == token)?;
        Some(&file.reference)
    }

    /// 要发送的文字里哪些是贴上来的。
    pub(super) fn pastes(&self, text: &str) -> Vec<Range<usize>> {
        let marks = self.marks(text, true).into_iter();
        marks
            .filter(|(_, file)| file.pasted())
            .map(|(range, _)| range)
            .collect()
    }

    /// 把小胶囊换回它的内容，可以接着改。
    pub(super) fn unfold(&mut self, token: &str) {
        let Some(body) = self.pasted(token).map(str::to_owned) else {
            return;
        };
        if let Some(at) = self.text().find(token) {
            self.buffer.jump(at, false);
            self.buffer.jump(at + token.len(), true);
            self.insert(&body);
        }
    }

    /// 正文里的附件。`word` 是「图片」一词。
    pub(super) fn pills(&self, text: &str, word: &str) -> Vec<Pill> {
        let mut count = 0;
        let pills = self.tokens(text).into_iter().map(|(range, file)| {
            let label = if file.picture().is_some() {
                count += 1;
                format!("{word} {count}")
            } else {
                file.name.clone()
            };
            Pill {
                range,
                token: file.token.clone(),
                label,
                kind: file.kind.clone(),
                picture: file
                    .picture()
                    .map(|path| Picture::file(path.clone(), String::new())),
                size: file.size,
            }
        });
        pills.collect()
    }

    /// 写给用户看的一句：引用与占位都换成「[图片 1]」这样的名称。
    pub(super) fn caption(&self, text: &str, word: &str) -> String {
        self.named(self.compact(text), word)
    }

    /// 同上，但贴上来的内容照原样留着。
    pub(super) fn readable(&self, text: &str, word: &str) -> String {
        self.named(self.shorten(text, false), word)
    }

    fn named(&self, mut text: String, word: &str) -> String {
        for pill in self.pills(&text, word).into_iter().rev() {
            text.replace_range(pill.range, &format!("[{}]", pill.label));
        }
        text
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
    /// 贴上来的内容自成一段。
    fn expand(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for (range, file) in self.tokens(text) {
            out.push_str(&text[at..range.start]);
            at = range.end;
            if file.pasted() {
                out.truncate(out.trim_end_matches(' ').len());
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&file.reference);
                at = text.len() - text[at..].trim_start_matches(' ').len();
                if at < text.len() && !text[at..].starts_with('\n') {
                    out.push('\n');
                }
                continue;
            }
            if out.chars().next_back().is_some_and(|c| !c.is_whitespace()) {
                out.push(' ');
            }
            out.push_str(&file.reference);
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
        self.shorten(text, true)
    }

    fn shorten(&self, text: &str, pastes: bool) -> String {
        let mut out = String::with_capacity(text.len().min(4096));
        let mut at = 0;
        for (range, file) in self.marks(text, pastes) {
            out.push_str(&text[at..range.start]);
            out.push_str(&file.token);
            at = range.end;
        }
        out + &text[at..]
    }

    /// 文字里的引用，按先后排列。贴上来的内容里碰巧出现的路径不算。
    fn marks(&self, text: &str, pastes: bool) -> Vec<(Range<usize>, &Attachment)> {
        let known = self
            .files
            .iter()
            .filter(|file| (pastes || !file.pasted()) && file.reference.len() <= text.len());
        let mut found: Vec<_> = known
            .flat_map(|file| {
                text.match_indices(&file.reference)
                    .map(move |(at, s)| (at..at + s.len(), file))
            })
            .filter(|(range, _)| alone(text, range))
            .collect();
        found.sort_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
        found.dedup_by(|b, a| b.0.start < a.0.end);
        found
    }

    /// 文字里的图片附件，占位与 CLI 的写法都认，按先后排列。
    pub(super) fn pictures(&self, text: &str) -> Vec<Picture> {
        let mut found: Vec<_> = self
            .files
            .iter()
            .filter_map(|file| {
                let path = file.picture()?;
                let marks = [&file.token, &file.reference].into_iter();
                let (at, mark) = marks.filter_map(|m| Some((text.find(m)?, m))).min()?;
                Some((at, Picture::file(path.clone(), mark.clone())))
            })
            .collect();
        found.sort_by_key(|(at, _)| *at);
        found.into_iter().map(|(_, picture)| picture).collect()
    }

    /// 去掉一个附件的占位，光标留在原来的内容旁边。
    pub(super) fn detach(&mut self, token: &str) {
        while let Some(at) = self.text().find(token) {
            let end = at + token.len();
            let end = end + usize::from(self.text()[end..].starts_with(' '));
            self.buffer.jump(at, false);
            self.buffer.jump(end, true);
            if !self.insert("") || self.text().len() > at && self.text()[at..].starts_with(token) {
                return;
            }
        }
    }

    /// 换上重新读到的历史。正在翻看时不换，免得位置错乱。
    pub(super) fn remember(&mut self, past: Vec<Past>) {
        if self.browsing.is_none() {
            self.history
                .retain(|text| !past.iter().any(|said| said.text == *text));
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
        let text = if let Some(said) = self.past.get(next).cloned() {
            for (label, body) in said.pasted {
                let size = body.len() as u64;
                self.register(&label, body, Kind::Paste, size);
            }
            self.compact(&said.text)
        } else if let Some(said) = self.history.get(next - self.past.len()) {
            self.compact(said)
        } else {
            std::mem::take(&mut self.draft)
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

    /// 附件的占位像一个字：光标停在中间时，挪到它的一端。
    fn settle(&mut self, forward: impl Fn(&Range<usize>) -> bool) {
        let caret = self.buffer.caret;
        let mut ranges = self.tokens(self.text()).into_iter().map(|(range, _)| range);
        let inside = ranges.find(|range| range.start < caret && caret < range.end);
        if let Some(range) = inside {
            let to = if forward(&range) {
                range.end
            } else {
                range.start
            };
            let extend = self.buffer.anchor != caret;
            self.buffer.jump(to, extend);
        }
    }

    /// 编辑键。返回 false 表示这个键与输入框无关。
    fn key(&mut self, name: &str, ctrl: bool, shift: bool, cx: &mut Context<Workspace>) -> bool {
        let before = self.buffer.caret;
        let handled = self.press(name, ctrl, shift, cx);
        let after = self.buffer.caret;
        self.settle(|_| after > before);
        handled
    }

    /// 点选到的位置，落在小胶囊里时取近的一端。
    fn point(&mut self, position: Point<Pixels>, extend: bool) {
        let at = self.at(position);
        self.buffer.jump(at, extend);
        self.settle(|range| at - range.start > range.end - at);
    }

    fn press(&mut self, name: &str, ctrl: bool, shift: bool, cx: &mut Context<Workspace>) -> bool {
        match name {
            "a" if ctrl => self.buffer.select_all(),
            "c" | "x" if ctrl => {
                let range = self.buffer.selection();
                if !range.is_empty() {
                    let text = self.expand(&self.text()[range]);
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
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

/// 贴上来的一大段叫「已粘贴 300 行」，只有一两行的按字数。
pub(super) fn paste_label(text: &str, chinese: bool) -> String {
    let lines = text.lines().count();
    let chars = text.chars().count();
    match (lines > 1, chinese) {
        (true, true) => format!("已粘贴 {lines} 行"),
        (true, false) => format!("Pasted {lines} lines"),
        (false, true) => format!("已粘贴 {chars} 字"),
        (false, false) => format!("Pasted {chars} characters"),
    }
}

impl Workspace {
    /// 输入目标正是对话视图时返回标签。
    pub(super) fn chat_target(&self) -> Option<u64> {
        self.active().filter(|id| self.chat_shown(*id))
    }

    pub(crate) fn chat_insert(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.chat_target() else {
            return false;
        };
        if let Some(view) = self.chat_mut(id)
            && view.card_input_active()
        {
            view.selection = None;
            let text: String = text.chars().filter(|c| !c.is_control()).collect();
            view.answer.insert(&text, MAX_ANSWER_CHARS);
            return true;
        }
        // 回车由按键处理；这里只接收输入法与字符。
        let text: String = text
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect();
        if let Some(view) = self.chat_mut(id) {
            view.selection = None;
            view.composer.insert(&text);
        }
        self.chat_mention(id, true, cx);
        true
    }

    pub(crate) fn chat_paste_text(&mut self, id: u64, text: &str, cx: &mut Context<Self>) {
        if let Some(view) = self.chat_mut(id)
            && view.card_input_active()
        {
            view.selection = None;
            let text: String = text
                .replace("\r\n", " ")
                .replace(['\r', '\n'], " ")
                .chars()
                .filter(|c| !c.is_control())
                .collect();
            view.answer.insert(&text, MAX_ANSWER_CHARS);
            cx.notify();
            return;
        }
        let text: String = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect();
        let chinese = self.lang() == crate::model::Language::Chinese;
        let accepted = self.chat_mut(id).is_some_and(|view| {
            view.selection = None;
            let label = |body: &str| paste_label(body, chinese);
            view.composer.paste(&text, label)
        });
        if !accepted {
            self.show(
                self.t(
                    "未粘贴：输入框最多 512 KiB",
                    "Not pasted: the message box holds up to 512 KiB",
                ),
                cx,
            );
        }
        self.chat_mention(id, false, cx);
        cx.notify();
    }

    /// 图片与文件先以小胶囊留在输入框，发送时换成 CLI 能读的写法。
    pub(crate) fn chat_attach(&mut self, id: u64, path: &Path) -> bool {
        self.chat_refer(id, path, None)
    }

    /// `folder` 为空时自己去看是不是文件夹。
    pub(super) fn chat_refer(&mut self, id: u64, path: &Path, folder: Option<bool>) -> bool {
        let Some(tab) = self.tab(id) else {
            return false;
        };
        let Some(session) = tab.session() else {
            return false;
        };
        let Some(cli) = cli::adapter(tab.tool) else {
            return false;
        };
        let meta = crate::local_fs::local_drive_metadata(path);
        let folder = folder.unwrap_or_else(|| meta.as_ref().is_some_and(|meta| meta.is_dir()));
        let place = session.wsl.as_ref();
        let Some(reference) = reference(cli, path, folder, &session.cwd, place) else {
            return false;
        };
        let kind = if folder {
            Kind::Folder
        } else if is_picture(path) {
            Kind::Picture(path.to_owned())
        } else {
            Kind::File
        };
        let label = match (path.file_name(), &kind) {
            (Some(name), Kind::File | Kind::Folder) => name.to_string_lossy().into_owned(),
            _ => format!("{} 1", self.picture_word()),
        };
        let size = meta.filter(|_| !folder).map_or(0, |meta| meta.len());
        let Some(view) = self.chat_mut(id) else {
            return false;
        };
        view.composer.attach(&label, reference, kind, size);
        true
    }

    pub(super) fn picture_word(&self) -> &'static str {
        self.t("图片", "Image")
    }

    /// 在「快捷键」里设置的组合先于输入框自己的按键，与终端里一致。
    /// 返回 Some(true) 表示在这里处理完了，Some(false) 表示交给通用的处理。
    fn chat_shortcut(
        &mut self,
        id: u64,
        key: &gpui::Keystroke,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let action = self.prefs.appearance.shortcut_action(key, true)?;
        if action == "c" {
            let has_composer_sel = self
                .chat(id)
                .is_some_and(|view| !view.composer.buffer.selection().is_empty());
            if !has_composer_sel && self.chat_copy_selection(id, cx) {
                return Some(true);
            }
            return None;
        }
        let view = self.chat_mut(id)?;
        match action {
            "up" | "down" => {
                let page = view.list.viewport_bounds().size.height * 0.85;
                view.list
                    .scroll_by(if action == "up" { -page } else { page });
            }
            "top" => view.list.scroll_to(ListOffset::default()),
            "bottom" => {
                view.list.set_follow_mode(FollowMode::Tail);
                view.list.scroll_to_end();
            }
            _ => return Some(false),
        }
        cx.notify();
        Some(true)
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
        if plain && name == "escape" && self.chat_close_card(id, cx) {
            return true;
        }
        if plain && !event.is_held && self.chat_dial_key(id, name, cx) {
            return true;
        }
        if plain && self.chat_mention_key(id, name, event.is_held, cx) {
            return true;
        }
        if let Some(handled) = self.chat_shortcut(id, key, cx) {
            return handled;
        }
        if name == "c"
            && m.control
            && !m.shift
            && !m.alt
            && self
                .chat(id)
                .is_some_and(|view| view.composer.buffer.selection().is_empty())
            && self.chat_copy_selection(id, cx)
        {
            return true;
        }
        let newline = self.prefs.appearance.newline_with_ctrl();
        let Some(view) = self.chat_mut(id) else {
            return false;
        };
        // 提问卡片里的行内手动输入框激活时，按键由它接管；普通字符交回输入法/chat_insert。
        if view.card_input_active() {
            if m.alt {
                return false;
            }
            let menu_nav = view.screen.menu.as_ref().map(|menu| {
                let count = menu.choices.len();
                let at = view.pick.filter(|i| *i < count).unwrap_or(menu.selected);
                (count, at)
            });
            match name {
                "a" if m.control => view.answer.select_all(),
                "c" | "x" if m.control => {
                    let selected = view.answer.selected_text().to_owned();
                    if !selected.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(selected));
                        if name == "x" {
                            view.answer.edit("backspace");
                        }
                    }
                }
                "backspace" | "delete" | "left" | "right" | "home" | "end" if !m.control => {
                    view.answer.edit(name);
                }
                "up" | "down" if plain => {
                    if let Some((count, at)) = menu_nav {
                        view.pick = Some(if name == "up" {
                            (at + count - 1) % count
                        } else {
                            (at + 1) % count
                        });
                    }
                }
                "enter" if !m.control && !m.shift && !event.is_held => {
                    self.chat_submit_answer(id, cx);
                    return true;
                }
                "enter" => {}
                "escape" if !event.is_held => {
                    if !view.answer.query.is_empty() {
                        view.answer = crate::find::Line::default();
                    } else if view.screen.is_asking() {
                        self.chat_asking_back(id, cx);
                        return true;
                    } else {
                        self.chat_press(id, "escape", cx);
                        return true;
                    }
                }
                "tab" if !m.control => {}
                _ => return false,
            }
            cx.notify();
            return true;
        }
        // 强度菜单画成滑杆时，左右键在各档之间移动。
        if plain
            && view.composer.blank()
            && matches!(name, "left" | "right")
            && let Some(menu) = &view.screen.menu
            && let Some(ladder) = cli::models::ladder(menu)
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
                    let target = n - 1;
                    let is_write_in = view
                        .screen
                        .menu
                        .as_ref()
                        .and_then(|menu| menu.choices.get(target))
                        .is_some_and(|choice| choice.write_in.is_some());
                    if is_write_in {
                        view.pick = Some(target);
                        cx.notify();
                    } else {
                        self.chat_choose(id, target, cx);
                    }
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
            let past = snapshot.prompts().into_iter();
            let past = past.map(|text| Past {
                text,
                pasted: Vec::new(),
            });
            view.composer.remember(past.collect());
        }
        match name {
            // 与回车相反的那种方式：排队时插队，插队时排队。
            "enter" if m.control && !m.shift && !m.alt && !newline => {
                if !event.is_held {
                    self.chat_submit(id, true, cx);
                }
            }
            "enter" if m.shift || m.alt || m.control => {
                view.composer.insert("\n");
            }
            "j" if m.control => {
                view.composer.insert("\n");
            }
            "enter" if !event.is_held => self.chat_submit(id, false, cx),
            "enter" => {}
            "escape" if view.working && !event.is_held => self.chat_interrupt(id, cx),
            // 正在填写回答，返回选项或取消。
            "escape" if view.screen.is_asking() && !event.is_held => {
                self.chat_asking_back(id, cx);
            }
            "escape" => {
                let had_chat_sel = view.selection.take().is_some();
                let caret = view.composer.buffer.caret;
                view.composer.buffer.jump(caret, false);
                if had_chat_sel {
                    cx.notify();
                    return true;
                }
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
        self.chat_mention(id, false, cx);
        cx.notify();
        true
    }

    pub(super) fn chat_field(
        &self,
        id: u64,
        view: &View,
        hint: String,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let composer = &view.composer;
        let buffer = &composer.buffer;
        let active = self.chat_target() == Some(id)
            && !view.card_input_active()
            && self.find.is_none()
            && self.menu.is_none()
            && self.viewing.is_none()
            && self.tree_edit.is_none();
        let preedit = if active { self.preedit.as_str() } else { "" };
        let empty = buffer.text.is_empty() && preedit.is_empty();
        let caret = buffer.caret.min(buffer.text.len());
        let display = if empty {
            hint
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
        let picked = buffer.selection();
        let pills: Vec<_> = composer
            .pills(&buffer.text, self.picture_word())
            .into_iter()
            .map(|mut pill| {
                let on = active && picked.start <= pill.range.start && pill.range.end <= picked.end;
                if pill.range.start >= caret {
                    pill.range = pill.range.start + preedit.len()..pill.range.end + preedit.len();
                }
                (pill, on)
            })
            .collect();
        // 占位只用来占地方：与底色同色，再由小胶囊盖住。
        let hidden = pills.iter().map(|(pill, _)| {
            let style = HighlightStyle {
                color: Some(rgb(p.panel).into()),
                background_color: Some(rgb(p.panel).into()),
                ..Default::default()
            };
            (pill.range.clone(), style)
        });
        let hidden: Vec<_> = hidden.collect();
        let at = if empty { 0 } else { caret + preedit.len() };
        let styled = StyledText::new(display).with_highlights(
            gpui::combine_highlights(
                gpui::combine_highlights(marks, selection).collect::<Vec<_>>(),
                hidden,
            )
            .collect::<Vec<_>>(),
        );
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
                let height = layout.line_height();
                let mut drawn = Vec::new();
                for (pill, on) in pills {
                    let spot = |index| layout.position_for_index(index);
                    let (Some(from), Some(next), Some(to)) = (
                        spot(pill.range.start),
                        spot(pill.range.start + 1),
                        spot(pill.range.end),
                    ) else {
                        continue;
                    };
                    // 整颗换到下一行时，起点报的还是上一行末尾。
                    let from = if next.y > from.y {
                        point(bounds.left(), next.y)
                    } else {
                        from
                    };
                    let right = if to.y == from.y { to.x } else { bounds.right() };
                    let place = Bounds::new(from, size(right - from.x, height));
                    drawn.push(gallery::draw_pill(
                        id, pill, place, on, &entity, p, window, cx,
                    ));
                }
                if !active {
                    return (None, drawn);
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
                (Some(rect), drawn)
            },
            move |_, (rect, drawn), window, cx| {
                for mut pill in drawn {
                    pill.paint(window, cx);
                }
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
                        view.selection = None;
                        let composer = &mut view.composer;
                        composer.point(e.position, e.modifiers.shift);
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
                    ui.chat_mention(id, false, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |ui, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left)
                    && !cx.has_active_drag()
                    && let Some(view) = ui.chat_mut(id)
                {
                    let before = view.composer.buffer.caret;
                    view.composer.point(e.position, true);
                    if view.composer.buffer.caret != before {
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
                    .line_height(px(23.))
                    .text_color(rgb(if empty { p.muted } else { p.text }))
                    .child(styled)
                    .child(overlay),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tool;

    fn past(texts: &[&str]) -> Vec<Past> {
        let said = |text: &&str| Past {
            text: (*text).into(),
            pasted: Vec::new(),
        };
        texts.iter().map(said).collect()
    }

    #[test]
    fn attachments_become_references_with_spaces_and_back() {
        let mut composer = Composer::default();
        let shown = |composer: &Composer, text: &str| composer.caption(text, "图片");
        composer.insert("看这张");
        let picture = Kind::Picture("C:/a b/1.png".into());
        composer.attach("图片 1", "@\"C:/a b/1.png\"".into(), picture, 9);
        composer.insert("和");
        composer.attach("说明.md", "@docs/说明.md".into(), Kind::File, 0);
        let draft = "看这张 [图片 1] 和 [说明.md] ";
        assert_eq!(shown(&composer, composer.text()), draft);
        let sent = composer.take();
        assert_eq!(sent, "看这张 @\"C:/a b/1.png\" 和 @docs/说明.md ");
        assert!(composer.blank());
        assert_eq!(shown(&composer, &sent), draft);
        composer.insert("新的");
        composer.restore(sent.clone());
        let text = composer.text().to_owned();
        assert_eq!(shown(&composer, &text), format!("{draft}\n新的"));
        // 占位与发出去的写法指的是同一张图；其他文件不算图片。
        for text in [&text, &sent] {
            let pictures = composer.pictures(text);
            assert_eq!(pictures.len(), 1);
            assert!(text.contains(&pictures[0].mention));
        }
        composer.detach(&composer.pictures(&text)[0].mention.clone());
        assert_eq!(
            shown(&composer, composer.text()),
            "看这张 和 [说明.md] \n新的"
        );
        assert!(composer.pictures(composer.text()).is_empty());
    }

    #[test]
    fn a_pill_behaves_like_one_character() {
        let mut composer = Composer::default();
        for path in ["/a/1.png", "/b/1.png"] {
            composer.attach("图片 1", path.into(), Kind::Picture(path.into()), 0);
        }
        // 同名的两张图各有自己的占位，按先后编号。
        let pills = composer.pills(composer.text(), "图片");
        let labels: Vec<_> = pills.iter().map(|pill| pill.label.as_str()).collect();
        assert_eq!(labels, ["图片 1", "图片 2"]);
        let (first, second) = (pills[0].range.clone(), pills[1].range.clone());
        assert!(
            composer.text()[first.clone()]
                .bytes()
                .all(|b| b.is_ascii_graphic())
        );
        // 光标从哪边进来，就从另一边出去。
        composer.buffer.jump(first.start + 1, false);
        composer.settle(|_| true);
        assert_eq!(composer.buffer.caret, first.end);
        composer.buffer.jump(second.start, false);
        composer.buffer.jump(second.end - 1, true);
        composer.settle(|_| false);
        assert_eq!(composer.buffer.selection(), second.start..second.start);
        // 去掉第一张，剩下的那张改叫「图片 1」。
        composer.detach(&pills[0].token);
        assert_eq!(composer.caption(composer.text(), "图片"), "[图片 1] ");
        // 同一个文件再附一次，仍是同一张。
        composer.attach(
            "图片 1",
            "/b/1.png".into(),
            Kind::Picture("/b/1.png".into()),
            0,
        );
        assert_eq!(composer.take().trim(), "/b/1.png /b/1.png");
    }

    #[test]
    fn a_reference_follows_the_cli_and_project() {
        let project = Path::new("/work/项目");
        let inside = project.join("src/a b.rs");
        let outside = Path::new("/tmp/1.png");
        let refer =
            |tool, path: &Path, folder| reference(cli::adapter(tool)?, path, folder, project, None);
        let claude = |path: &Path| refer(Tool::Claude, path, false);
        assert_eq!(claude(&inside).as_deref(), Some("@\"src/a b.rs\""));
        assert_eq!(claude(outside).as_deref(), Some("@/tmp/1.png"));
        let codex = |path: &Path| refer(Tool::Codex, path, false);
        // 图片要单独粘贴，引号让它从文字里分得出来。
        assert_eq!(codex(outside).as_deref(), Some("\"/tmp/1.png\""));
        let picture = project.join("a.png");
        assert_eq!(
            codex(&picture),
            Some(format!("\"{}\"", picture.to_str().unwrap()))
        );
        // 其他文件与它自己补全的一样，写相对路径。
        assert_eq!(codex(&inside).as_deref(), Some("'src/a b.rs'"));
        let folder = project.join("src");
        assert_eq!(refer(Tool::Claude, &folder, true).as_deref(), Some("@src/"));
        assert_eq!(refer(Tool::Codex, &folder, true).as_deref(), Some("src/"));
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
        composer.remember(past(&["很早", "两行\n第二行"]));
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
        composer.remember(past(&["很早", "这里发的"]));
        assert!(composer.browse(true) && composer.text() == "这里发的");
        assert!(composer.browse(true) && composer.text() == "很早");
    }

    #[test]
    fn a_long_paste_becomes_a_pill_and_keeps_every_line() {
        let label = |body: &str| paste_label(body, true);
        let mut composer = Composer::default();
        // 短的照常留在文字里。
        assert!(composer.paste("一\n二\n三", label));
        assert_eq!(composer.text(), "一\n二\n三");
        composer.set("");
        let log = (0..300).map(|i| format!("  报错 {i} src/net\n"));
        let log: String = log.collect();
        composer.insert("帮我看这个：");
        assert!(composer.paste(&log, label));
        composer.insert("先看 ");
        composer.attach("net", "src/net".into(), Kind::Folder, 0);
        let draft = "帮我看这个： [已粘贴 300 行] 先看 [net] ";
        assert_eq!(composer.caption(composer.text(), "图片"), draft);
        let sent = composer.take();
        let body = log.trim_end();
        assert_eq!(sent, format!("帮我看这个：\n{body}\n先看 src/net "));
        // 贴上来的那一段原样认得出来，里面碰巧有的路径不算引用。
        let pastes = composer.pastes(&sent);
        assert_eq!(pastes.len(), 1);
        assert_eq!(&sent[pastes[0].clone()], body);
        assert_eq!(
            composer.caption(&sent, "图片"),
            "帮我看这个：\n[已粘贴 300 行]\n先看 [net] "
        );
        assert!(composer.readable(&sent, "图片").contains("报错 299"));
        // 翻出来仍是小胶囊，发出去还是同样的内容。
        assert!(composer.browse(true));
        assert!(composer.text().len() < 200);
        assert!(composer.take() == sent);
        // 开头的缩进也留着，单独一段时同样认得出来。
        assert!(composer.paste(&log, label));
        assert!(composer.take().trim_end() == body);
        assert!(composer.browse(true) && composer.text().len() < 40);
        composer.set("");
        // 展开后可以接着改。
        assert!(composer.paste(&log, label));
        let token = composer.pills(composer.text(), "图片")[0].token.clone();
        assert_eq!(composer.pasted(&token), Some(body));
        composer.unfold(&token);
        assert_eq!(composer.text().trim_end(), body);
        // 附件太多时先忘掉用不上的，正文里的不动。
        composer.set("");
        assert!(composer.paste(&log, label));
        for i in 0..MAX_FILES * 2 {
            composer.register("a", format!("/a/{i}"), Kind::File, 0);
        }
        assert!(composer.files.len() <= MAX_FILES);
        assert!(composer.take().trim_end() == body);
        // 一条消息的总长有上限。
        assert!(composer.paste(&"长".repeat(MAX_TEXT / 6), label));
        assert!(!composer.paste(&"文".repeat(MAX_TEXT / 5), label));
    }

    #[test]
    fn a_pasted_exclamation_mark_is_not_a_command() {
        let label = |body: &str| paste_label(body, true);
        let mut composer = Composer::default();
        assert!(composer.paste("! [rejected] main -> main\n", label));
        assert_eq!(composer.caption(composer.text(), "图片"), "[已粘贴 25 字] ");
        let sent = composer.take();
        assert_eq!(composer.pastes(&sent).first(), Some(&(0..25)));
        // 前面已经有字，或是自己打的，都照常。
        composer.insert("为什么 ");
        assert!(composer.paste("!x", label));
        assert_eq!(composer.text(), "为什么 !x");
        composer.set("");
        composer.insert("! git status");
        let sent = composer.take();
        assert!(composer.pastes(&sent).is_empty());
    }

    #[test]
    fn a_path_inside_another_word_is_not_a_reference() {
        let mut composer = Composer::default();
        composer.attach("net", "src/net".into(), Kind::File, 0);
        composer.take();
        assert_eq!(
            composer.caption("src/network 和 src/net 与 xsrc/net", "图片"),
            "src/network 和 [net] 与 xsrc/net"
        );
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
