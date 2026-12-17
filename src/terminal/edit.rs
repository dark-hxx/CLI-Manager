//! 输入归 PTY 所有。只跟踪本会话发送的当前行，操作前与光标两侧的实际回显逐格核对。
use super::*;
use alacritty_terminal::term::cell::Flags;
use gpui::Keystroke;
use std::ops::Range;
use zeroize::{Zeroize, Zeroizing};

const MAX_CHARS: usize = 8192;

#[derive(Default)]
pub(super) struct Input {
    text: Zeroizing<Vec<char>>,
    cursor: usize,
    // Shift 只扩展网格高亮，收起或编辑时才移动真实光标，避免回显重绘抹掉选区。
    selection: Option<(usize, usize)>,
}

impl Session {
    pub(crate) fn edit_key(&self, key: &Keystroke, tool: Tool) -> bool {
        let m = key.modifiers;
        if m.alt || m.platform {
            return false;
        }
        let name = key.key.as_str();
        let action = match (m.control, m.shift, name) {
            (true, false, "a") => Action::All,
            (false, true, "left" | "right") if tool != Tool::Codex => {
                Action::Extend(name == "right")
            }
            (false, false, "left" | "right") => Action::Collapse(name == "right"),
            (false, false, "backspace" | "delete") => Action::Delete,
            _ => return false,
        };
        let bytes = self.edit.borrow_mut().handle(&mut self.term.lock(), action);
        let Some(bytes) = bytes else { return false };
        if !bytes.is_empty() && !self.done() {
            let _ = self.tx.send(Msg::Input(bytes.into()));
        }
        true
    }
}

enum Action {
    All,
    Extend(bool),
    Collapse(bool),
    Delete,
}

impl Input {
    pub(super) fn end_selection(&mut self) {
        self.selection = None;
    }

    fn reset(&mut self) {
        self.text.zeroize();
        self.cursor = 0;
        self.end_selection();
    }

    // 对粘贴和 IME 提交只合并一次待删除选区，不重放旧输入（尤其不能重放回车）。
    pub(super) fn prepare<T: EventListener>(&mut self, term: &Term<T>, bytes: &mut Vec<u8>) {
        let data = bytes.as_slice();
        let pasted = data
            .strip_prefix(b"\x1b[200~")
            .and_then(|s| s.strip_suffix(b"\x1b[201~"));
        let payload = pasted.unwrap_or(data);
        let text = (payload.len() <= MAX_CHARS * 4)
            .then(|| std::str::from_utf8(payload).ok())
            .flatten()
            .filter(|s| !s.chars().any(char::is_control));
        if pasted.is_some() || text.is_some() {
            let prefix = if term.selection.is_some()
                && let Some(range) = self.selected_input(term)
            {
                self.erase(range, *term.mode())
            } else {
                Vec::new()
            };
            if let Some(text) = text
                && self.text.len() + text.chars().count() <= MAX_CHARS
            {
                self.text.splice(self.cursor..self.cursor, text.chars());
                self.cursor += text.chars().count();
            } else {
                self.reset();
            }
            if !prefix.is_empty() {
                bytes.splice(..0, prefix);
            }
        } else {
            match data {
                b"\x1b[D" | b"\x1bOD" => self.cursor = self.cursor.saturating_sub(1),
                b"\x1b[C" | b"\x1bOC" => self.cursor = (self.cursor + 1).min(self.text.len()),
                b"\x1b[H" | b"\x1bOH" => self.cursor = 0,
                b"\x1b[F" | b"\x1bOF" => self.cursor = self.text.len(),
                b"\x7f" | b"\x1b[127u" if self.cursor > 0 => {
                    self.cursor -= 1;
                    self.text.remove(self.cursor);
                }
                b"\x1b[3~" if self.cursor < self.text.len() => {
                    self.text.remove(self.cursor);
                }
                // 提交、中断、补全、历史导航及未知控制序列都可能换掉整行。
                _ => self.reset(),
            }
        }
        self.end_selection();
    }

    fn handle<T: EventListener>(&mut self, term: &mut Term<T>, action: Action) -> Option<Vec<u8>> {
        let selected = term.selection.as_ref().is_some_and(|s| !s.is_empty());
        if !selected {
            self.end_selection();
        }
        match action {
            Action::All | Action::Extend(_) => {
                let Some(cells) = self.echo(term) else {
                    // 无回显时不能用猜测的宽度选中提示符、密码或历史输出。
                    if matches!(action, Action::All) {
                        term.selection = None;
                        self.end_selection();
                    }
                    return Some(Vec::new());
                };
                let (anchor, focus) = if let Action::Extend(right) = action {
                    let (anchor, old) = self.selection.unwrap_or((self.cursor, self.cursor));
                    let next = if right {
                        (old + 1).min(cells.len())
                    } else {
                        old.saturating_sub(1)
                    };
                    (anchor, next)
                } else {
                    (0, cells.len())
                };
                if anchor == focus {
                    self.end_selection();
                    term.selection = None;
                } else {
                    let start = cells[anchor.min(focus)];
                    let end = cells[anchor.max(focus) - 1];
                    let mut sel = Selection::new(SelectionType::Simple, start, Side::Left);
                    sel.update(end, Side::Right);
                    term.scroll_to_point(if focus < anchor { start } else { end });
                    term.selection = Some(sel);
                    self.selection = Some((anchor, focus));
                }
                Some(Vec::new())
            }
            Action::Collapse(_) if self.selection.is_none() => None,
            Action::Delete if !selected => None,
            Action::Collapse(_) | Action::Delete => {
                let range = self.selected_input(term);
                term.selection = None;
                self.end_selection();
                // 历史、搜索、跨提示符或回显已变化的选区只能取消，不能删掉真实输入。
                let Some(range) = range else {
                    return Some(Vec::new());
                };
                let mode = *term.mode();
                Some(match action {
                    Action::Collapse(right) => {
                        self.move_to(if right { range.end } else { range.start }, mode)
                    }
                    _ => self.erase(range, mode),
                })
            }
        }
    }

    fn move_to(&mut self, target: usize, mode: TermMode) -> Vec<u8> {
        let direction = if target < self.cursor { b'D' } else { b'C' };
        let prefix = if mode.contains(TermMode::APP_CURSOR) {
            b'O'
        } else {
            b'['
        };
        let bytes = [27, prefix, direction].repeat(target.abs_diff(self.cursor));
        self.cursor = target;
        bytes
    }

    fn erase(&mut self, range: Range<usize>, mode: TermMode) -> Vec<u8> {
        // 不使用 Ctrl+U：CMD / PSReadLine / CLI 对它的行为不同，也可能删除选区外内容。
        let mut bytes = self.move_to(range.end, mode);
        let backspace: &[u8] = if mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC) {
            b"\x1b[127u"
        } else {
            b"\x7f"
        };
        bytes.extend(backspace.repeat(range.len()));
        self.cursor = range.start;
        self.text.drain(range);
        bytes
    }

    fn selected_input<T: EventListener>(&self, term: &Term<T>) -> Option<Range<usize>> {
        let sel = term.selection.as_ref()?;
        if !matches!(sel.ty, SelectionType::Simple | SelectionType::Semantic) {
            return None;
        }
        let range = sel.to_range(term)?;
        let cells = self.echo(term)?;
        let normalize = |p: Point| {
            if p.column.0 > 0 && term.grid()[p].flags.contains(Flags::WIDE_CHAR_SPACER) {
                p.sub(term, Boundary::Grid, 1)
            } else {
                p
            }
        };
        let start = cells.binary_search(&normalize(range.start)).ok()?;
        let end = cells.binary_search(&normalize(range.end)).ok()?;
        Some(start..end + 1)
    }

    // 从实际光标向两侧匹配。按网格旗标跳过宽字占位，支持软折行，不按 UTF-8 字节推算列。
    fn echo<T: EventListener>(&self, term: &Term<T>) -> Option<Vec<Point>> {
        if self.text.is_empty() {
            return None;
        }
        let grid = term.grid();
        let cols = term.columns();
        let cursor = &grid.cursor;
        let index = cursor.point.line.0 as usize * cols
            + cursor.point.column.0
            + usize::from(cursor.input_needs_wrap);
        let visible = |offset: usize| {
            let point = Point::new(Line((offset / cols) as i32), Column(offset % cols));
            let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
            (!grid[point].flags.intersects(spacer)).then_some(point)
        };
        let mut left = (0..index).rev().filter_map(visible);
        let mut right = (index..term.screen_lines() * cols).filter_map(visible);
        let mut cells = vec![Point::default(); self.text.len()];
        for i in (0..self.cursor).rev().chain(self.cursor..self.text.len()) {
            let point = if i < self.cursor {
                left.next()?
            } else {
                right.next()?
            };
            let cell = &grid[point];
            if cell.c != self.text[i]
                || cell.flags.contains(Flags::HIDDEN)
                || cell.zerowidth().is_some_and(|marks| !marks.is_empty())
            {
                return None;
            }
            cells[i] = point;
        }
        Some(cells)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{event::VoidListener, vte::ansi::Processor};

    fn fixture(prompt: &str, echo: &str, typed: &str) -> (Input, Term<VoidListener>) {
        let mut term = Term::new(
            Config::default(),
            &Size {
                cols: 12,
                ..Size::INITIAL
            },
            VoidListener,
        );
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, prompt.as_bytes());
        let mut input = Input::default();
        input.prepare(&term, &mut typed.as_bytes().to_vec());
        parser.advance(&mut term, echo.as_bytes());
        (input, term)
    }

    #[test]
    fn select_current_input_across_wide_soft_wrap_and_replace_with_paste() {
        let (mut input, mut term) = fixture("old\r\nPS> ", "abcdefg中h", "abcdefg中h");
        assert_eq!(input.handle(&mut term, Action::All), Some(vec![]));
        assert_eq!(term.selection_to_string().as_deref(), Some("abcdefg中h"));
        let mut paste = b"\x1b[200~ok\x1b[201~".to_vec();
        input.prepare(&term, &mut paste);
        assert_eq!(
            paste,
            [vec![127; 9], b"\x1b[200~ok\x1b[201~".to_vec()].concat()
        );
        assert_eq!(&**input.text, &['o', 'k']);
        assert_eq!(input.cursor, 2);
    }

    #[test]
    fn keyboard_selection_collapse_and_delete_match_actual_cursor() {
        let (mut input, mut term) = fixture("PS> ", "a中b", "a中b");
        input.handle(&mut term, Action::Extend(false));
        input.handle(&mut term, Action::Extend(false));
        assert_eq!(term.selection_to_string().as_deref(), Some("中b"));
        input.handle(&mut term, Action::Extend(true));
        assert_eq!(
            input.handle(&mut term, Action::Collapse(false)).unwrap(),
            b"\x1b[D"
        );
        assert!(term.selection.is_none());
        term.grid_mut().cursor.point.column -= 1;
        input.handle(&mut term, Action::Extend(false));
        assert_eq!(term.selection_to_string().as_deref(), Some("中"));
        assert_eq!(input.handle(&mut term, Action::Delete), Some(vec![127]));
        assert_eq!(&**input.text, &['a', 'b']);
        assert_eq!(input.cursor, 1);
        assert!(input.handle(&mut term, Action::Delete).is_none());
    }

    #[test]
    fn mouse_selection_is_matched_by_position_not_text() {
        let (mut input, mut term) = fixture("aa\r\n> ", "aaaa", "aaaa");
        let select = |row, col| {
            let mut sel = Selection::new(
                SelectionType::Simple,
                Point::new(Line(row), Column(col)),
                Side::Left,
            );
            sel.update(Point::new(Line(row), Column(col + 1)), Side::Right);
            sel
        };
        term.selection = Some(select(0, 0));
        assert_eq!(input.handle(&mut term, Action::Delete), Some(vec![]));
        term.selection = Some(select(1, 3));
        let mut typed = "文".as_bytes().to_vec();
        input.prepare(&term, &mut typed);
        assert_eq!(typed, "\x1b[D\x7f\x7f文".as_bytes());
        assert_eq!(&**input.text, &['a', '文', 'a']);
    }

    #[test]
    fn hidden_or_stale_echo_and_submitted_input_never_edit_a_guessed_range() {
        for (echo, typed) in [("", "secret"), ("***", "abc"), ("test", "test\r"), ("", "")] {
            let (mut input, mut term) = fixture("PS> ", echo, typed);
            assert_eq!(input.handle(&mut term, Action::All), Some(vec![]));
            assert!(term.selection.is_none());
        }
        let (mut input, mut term) = fixture("PS> ", "ab", "ab");
        input.handle(&mut term, Action::All);
        term.grid_mut()[Line(0)][Column(4)].c = 'x';
        assert_eq!(input.handle(&mut term, Action::Delete), Some(vec![]));
        assert!(term.selection.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn conpty_selection_replaces_input_without_submitting_old_command() -> Result<()> {
        use std::time::{Duration, Instant};
        let tmp = tempfile::tempdir()?;
        let shell = tty::Shell::new(system_program("cmd.exe"), vec!["/D".into(), "/Q".into()]);
        let (session, _) = Session::start(tmp.path(), shell, HashMap::new())?;
        let press = |s| session.edit_key(&Keystroke::parse(s).unwrap(), Tool::Cmd);
        let deadline = Instant::now() + Duration::from_secs(12);
        assert!(press("ctrl-a"));
        assert!(!session.has_selection());
        assert!(session.input(b"echo OLD>old.txt".to_vec()));
        while session.selected().as_deref() != Some("echo OLD>old.txt") {
            assert!(Instant::now() < deadline && !session.done());
            std::thread::sleep(Duration::from_millis(30));
            assert!(press("ctrl-a"));
        }
        assert!(!session.edit_key(&Keystroke::parse("shift-left").unwrap(), Tool::Codex));
        assert!(session.input(b"echo NEW>new.txt".to_vec()));
        assert!(session.input(vec![13]));
        let output = tmp.path().join("new.txt");
        while !std::fs::read_to_string(&output).is_ok_and(|s| s.trim() == "NEW") {
            assert!(Instant::now() < deadline && !session.done());
            std::thread::sleep(Duration::from_millis(30));
        }
        assert!(!tmp.path().join("old.txt").exists());
        Ok(())
    }
}
