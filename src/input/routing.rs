use crate::{keys, terminal::Session, workspace::Workspace};
use alacritty_terminal::{Term, event::EventListener, term::TermMode};
use gpui::{ClipboardItem, Context, KeyDownEvent, KeyUpEvent, Window};

// 选区的检查、读取和清除在同一把网格锁下完成。即使选区内容为空也不能退化成中断。
#[derive(Debug, PartialEq)]
enum CtrlC {
    Copy(String),
    Interrupt,
    Ignore,
}

fn ctrl_c<T: EventListener>(term: &mut Term<T>, held: bool) -> CtrlC {
    if held {
        return CtrlC::Ignore;
    }
    if !term.selection.as_ref().is_some_and(|s| !s.is_empty()) {
        return CtrlC::Interrupt;
    }
    let text = term.selection_to_string();
    term.selection = None;
    match text {
        Some(s) if !s.is_empty() => CtrlC::Copy(s),
        _ => CtrlC::Ignore,
    }
}

// 重复按键沿用第一次按下时的目标及语义；弹窗里按下的回车不能在关闭后提交命令。
pub(crate) struct HeldEnter {
    tab: u64,
    session: uuid::Uuid,
    mode: TermMode,
    bytes: Vec<u8>,
}

fn protocol(mode: TermMode) -> TermMode {
    mode & (TermMode::KITTY_KEYBOARD_PROTOCOL | TermMode::ALT_SCREEN)
}

impl HeldEnter {
    fn matches(&self, session: &Session) -> bool {
        self.session == session.id && self.mode == protocol(session.mode()) && !session.done()
    }

    fn reports_events(&self) -> bool {
        self.bytes == b"\x1b[13;2u" && self.mode.contains(TermMode::REPORT_EVENT_TYPES)
    }
}

impl Workspace {
    fn handle_copy(&mut self, id: u64, interrupt: bool, held: bool, cx: &mut Context<Self>) {
        let Some(session) = self.session(id) else {
            return;
        };
        let action = ctrl_c(&mut session.term.lock(), held);
        match action {
            CtrlC::Copy(text) => {
                session.end_input_selection();
                self.selecting = None;
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.show(self.t("已复制选区", "Selection copied"), cx);
            }
            CtrlC::Interrupt if interrupt => {
                session.input(vec![3]);
            }
            _ => {}
        }
    }

    pub(crate) fn copy_and_clear(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.active() {
            self.handle_copy(id, false, false, cx);
        }
    }

    pub(crate) fn release_enter(&mut self) {
        if let Some(held) = self.held_enter.take()
            && held.reports_events()
            && let Some(session) = self.session(held.tab)
            && held.matches(session)
        {
            session.release_key(b"\x1b[13;2:3u".to_vec());
        }
    }

    pub(crate) fn key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "enter" && self.held_enter.is_some() {
            self.release_enter();
            cx.stop_propagation();
        }
    }

    pub(super) fn terminal_key(
        &mut self,
        id: u64,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        // 对话视图不处理的按键也不能落进看不见的终端。
        if self.chat_shown(id) {
            return false;
        }
        self.chat_yield(id);
        let key = &event.keystroke;
        let m = key.modifiers;
        if key.key.eq_ignore_ascii_case("c") && m.control && !m.shift && !m.alt && !m.platform {
            if cfg!(target_os = "macos") {
                // Cmd+C owns copying. Ctrl+C is ETX even in Kitty keyboard mode.
                if !event.is_held
                    && let Some(session) = self.session(id)
                {
                    session.input(vec![3]);
                }
            } else {
                self.handle_copy(id, true, event.is_held, cx);
            }
            return true;
        }
        let Some(tab) = self.tab(id) else {
            return false;
        };
        let Some(session) = tab.session() else {
            return false;
        };
        if !(cfg!(target_os = "macos") && m.control) && session.edit_key(key, tab.tool) {
            return true;
        }
        let mode = session.mode();
        if key.key == "enter" {
            if event.is_held {
                if let Some(held) = &self.held_enter
                    && held.tab == id
                    && held.matches(session)
                    && !held.bytes.is_empty()
                {
                    let repeat = if held.reports_events() {
                        b"\x1b[13;2:2u".to_vec()
                    } else {
                        held.bytes.clone()
                    };
                    session.input(repeat);
                }
                return true;
            }
            let bytes = self
                .prefs
                .appearance
                .composer_newline(key, tab.tool, mode)
                .map(<[u8]>::to_vec)
                .or_else(|| keys::encode(key, mode));
            let Some(bytes) = bytes else { return false };
            if !bytes.is_empty() && !session.input(bytes.clone()) {
                return true;
            }
            self.held_enter = Some(HeldEnter {
                tab: id,
                session: session.id,
                mode: protocol(mode),
                bytes,
            });
            return true;
        }
        let Some(bytes) = keys::encode(key, mode) else {
            return false;
        };
        session.input(bytes);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Size;
    use alacritty_terminal::{
        event::VoidListener,
        index::{Column, Line, Point, Side},
        selection::{Selection, SelectionType},
        term::Config,
        vte::ansi::Processor,
    };

    #[test]
    fn copy_clears_only_the_focused_grid_and_repeat_never_interrupts() {
        let grid = || {
            let mut term = Term::new(Config::default(), &Size::INITIAL, VoidListener);
            let mut parser: Processor = Processor::new();
            parser.advance(&mut term, "中ab".as_bytes());
            let mut sel = Selection::new(
                SelectionType::Simple,
                Point::new(Line(0), Column(0)),
                Side::Left,
            );
            sel.update(Point::new(Line(0), Column(3)), Side::Right);
            term.selection = Some(sel);
            term
        };
        let mut left = grid();
        let mut right = grid();
        assert_eq!(ctrl_c(&mut left, false), CtrlC::Copy("中ab".into()));
        assert!(left.selection.is_none());
        assert_eq!(ctrl_c(&mut left, true), CtrlC::Ignore);
        assert_eq!(ctrl_c(&mut right, true), CtrlC::Ignore);
        assert_eq!(right.selection_to_string().as_deref(), Some("中ab"));
        assert_eq!(ctrl_c(&mut left, false), CtrlC::Interrupt);
    }

    #[test]
    fn newline_release_only_for_negotiated_enhanced_shift_enter() {
        let mut held = HeldEnter {
            tab: 1,
            session: uuid::Uuid::nil(),
            mode: TermMode::DISAMBIGUATE_ESC_CODES,
            bytes: b"\x1b[13;2u".to_vec(),
        };
        assert!(!held.reports_events());
        held.mode.insert(TermMode::REPORT_EVENT_TYPES);
        assert!(held.reports_events());
        assert_ne!(
            protocol(held.mode),
            protocol(held.mode | TermMode::ALT_SCREEN)
        );
        held.bytes = b"\x1b\r".to_vec();
        assert!(!held.reports_events());
    }
}
