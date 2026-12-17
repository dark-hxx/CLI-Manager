//! 只向主动开启鼠标跟踪的前台网格发报告。与键盘输入不同，移动不能清选区或跳回底部。
use super::{Msg, Session, TermMode};
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mouse {
    Press,
    Release,
    Drag,
    Move,
    Wheel(i32),
}

#[derive(Default)]
pub(super) struct Pointer {
    pressed: Cell<bool>,
    last: Cell<Option<(usize, usize)>>,
}

impl Session {
    pub(crate) fn report_mouse(
        &self,
        action: Mouse,
        cell: (usize, usize),
        alt: bool,
        ctrl: bool,
    ) -> bool {
        let pointer = &self.pointer;
        match action {
            Mouse::Release if !pointer.pressed.replace(false) => return false,
            Mouse::Drag if !pointer.pressed.get() => return false,
            Mouse::Press | Mouse::Move => pointer.pressed.set(false),
            _ => {}
        }
        if self.done()
            || (matches!(action, Mouse::Move | Mouse::Drag)
                && pointer.last.replace(Some(cell)) == Some(cell))
        {
            return false;
        }
        let mut term = self.term.lock();
        if term.grid().display_offset() != 0 {
            return false;
        }
        let Some(bytes) = encode(*term.mode(), action, cell, alt, ctrl) else {
            return false;
        };
        if action == Mouse::Press {
            term.selection = None;
            pointer.pressed.set(true);
        }
        pointer.last.set(Some(cell));
        drop(term);
        self.tx.send(Msg::Input(bytes.into())).is_ok()
    }
}

fn encode(
    mode: TermMode,
    action: Mouse,
    (x, y): (usize, usize),
    alt: bool,
    ctrl: bool,
) -> Option<Vec<u8>> {
    // 1006 只决定编码，单独开启时不意味着应用要接收鼠标。
    if !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    let sgr = mode.contains(TermMode::SGR_MOUSE);
    let button = match action {
        Mouse::Press => 0,
        Mouse::Release if sgr => 0,
        Mouse::Release => 3,
        Mouse::Drag if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => 32,
        Mouse::Move if mode.contains(TermMode::MOUSE_MOTION) => 35,
        Mouse::Wheel(delta) if delta > 0 => 64,
        Mouse::Wheel(delta) if delta < 0 => 65,
        _ => return None,
    };
    let code = button | (u8::from(alt) << 3) | (u8::from(ctrl) << 4);
    let bytes = if sgr {
        let suffix = if action == Mouse::Release { 'm' } else { 'M' };
        format!("\x1b[<{code};{};{}{suffix}", x + 1, y + 1).into_bytes()
    } else {
        let mut bytes = vec![27, b'[', b'M', 32 + code];
        for pos in [x, y] {
            if mode.contains(TermMode::UTF8_MOUSE) {
                if pos >= 2015 {
                    return None;
                }
                let ch = char::from_u32(33 + pos as u32)?;
                bytes.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
            } else {
                // 传统编码超出第 223 格时不能回绕到另一列。移出范围松手仍须配对。
                let pos = if action == Mouse::Release {
                    pos.min(222)
                } else {
                    pos
                };
                bytes.push(u8::try_from(33 + pos).ok()?);
            }
        }
        bytes
    };
    match action {
        Mouse::Wheel(delta) => Some(bytes.repeat(delta.unsigned_abs().min(10) as usize)),
        _ => Some(bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{Term, event::VoidListener, term::Config, vte::ansi::Processor};

    #[test]
    fn sgr_tracks_application_requests_and_uses_one_based_cells() {
        let mut term = Term::new(
            Config::default(),
            &crate::terminal::Size::INITIAL,
            VoidListener,
        );
        let mut parser: Processor = Processor::new();
        let report = |mode, action| encode(mode, action, (5, 11), false, false);
        parser.advance(&mut term, b"\x1b[?1006h");
        assert_eq!(report(*term.mode(), Mouse::Press), None);
        parser.advance(&mut term, b"\x1b[?1003h");
        let mode = *term.mode();
        assert_eq!(report(mode, Mouse::Press).unwrap(), b"\x1b[<0;6;12M");
        assert_eq!(report(mode, Mouse::Release).unwrap(), b"\x1b[<0;6;12m");
        assert_eq!(report(mode, Mouse::Move).unwrap(), b"\x1b[<35;6;12M");
        assert_eq!(report(mode, Mouse::Drag).unwrap(), b"\x1b[<32;6;12M");
        assert_eq!(
            report(mode, Mouse::Wheel(-2)).unwrap(),
            b"\x1b[<65;6;12M".repeat(2)
        );
        assert_eq!(
            encode(mode, Mouse::Press, (599, 249), true, true).unwrap(),
            b"\x1b[<24;600;250M"
        );
        parser.advance(&mut term, b"\x1b[?1003l");
        assert_eq!(report(*term.mode(), Mouse::Press), None);
        assert_eq!(report(*term.mode(), Mouse::Wheel(1)), None);
    }

    #[test]
    fn legacy_mouse_respects_tracking_level_and_coordinate_limits() {
        let mode = TermMode::MOUSE_REPORT_CLICK;
        let report = |mode, action, x| encode(mode, action, (x, 0), false, false);
        assert_eq!(report(mode, Mouse::Press, 0).unwrap(), b"\x1b[M !!");
        assert_eq!(report(mode, Mouse::Drag, 0), None);
        assert_eq!(report(mode, Mouse::Press, 223), None);
        assert_eq!(report(mode, Mouse::Release, 223).unwrap(), b"\x1b[M#\xff!");
        let drag = TermMode::MOUSE_DRAG | TermMode::UTF8_MOUSE;
        assert_eq!(report(drag, Mouse::Move, 0), None);
        assert_eq!(report(drag, Mouse::Drag, 223).unwrap(), b"\x1b[M@\xc4\x80!");
    }

    #[cfg(windows)]
    #[test]
    fn shell_selection_and_scrollback_stay_local() -> anyhow::Result<()> {
        use super::super::{system_program, tty};
        use alacritty_terminal::{grid::Scroll, index::Side, selection::SelectionType};
        let dir = tempfile::tempdir()?;
        let shell = tty::Shell::new(system_program("cmd.exe"), vec!["/D".into(), "/Q".into()]);
        let (session, _) = Session::start(dir.path(), shell, Default::default())?;
        let report = |action| session.report_mouse(action, (0, 0), false, false);
        assert!(!report(Mouse::Press));
        assert!(!report(Mouse::Wheel(1)));
        let mut parser: Processor = Processor::new();
        parser.advance(&mut *session.term.lock(), &b"hello\r\n".repeat(60));
        parser.advance(&mut *session.term.lock(), b"\x1b[?1003h\x1b[?1006h");
        assert!(!report(Mouse::Release));
        assert!(!report(Mouse::Drag));
        session.scroll(Scroll::Top);
        session.select(0, 0, Side::Left, Some(SelectionType::Simple));
        session.select(4, 0, Side::Right, None);
        assert!(!report(Mouse::Press));
        assert!(!report(Mouse::Move));
        assert!(session.has_selection());
        assert!(session.term.lock().grid().display_offset() > 0);
        Ok(())
    }
}
