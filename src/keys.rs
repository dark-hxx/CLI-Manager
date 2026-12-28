use alacritty_terminal::term::TermMode;
use gpui::Keystroke;

/// 只编码终端控制键。普通文本（包括 Shift、空格和 AltGr 产生的文本）由 IME 提交。
pub(crate) fn encode(key: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let mods = key.modifiers;
    if mods.platform || (mods.control && mods.alt && key.key_char.is_some()) {
        return None;
    }
    let modifier = 1 + mods.shift as u8 + 2 * mods.alt as u8 + 4 * mods.control as u8;
    let report_all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let kitty = report_all || mode.contains(TermMode::DISAMBIGUATE_ESC_CODES);
    let name = key.key.as_str();
    let special = match name {
        "enter" => b'\r',
        "tab" => b'\t',
        "backspace" => 127,
        "escape" => 27,
        _ => return navigation(name, modifier, mode).or_else(|| chord(key, modifier, kitty)),
    };

    // 协商消歧后仍保留普通 Enter、Tab、Backspace，除非明确要求全部转义。
    if report_all || (kitty && (modifier != 1 || name == "escape")) {
        return Some(csi_u(special.into(), modifier));
    }
    let mut bytes = Vec::new();
    if mods.alt {
        bytes.push(27);
    }
    match name {
        "tab" if mods.shift => bytes.extend_from_slice(b"\x1b[Z"),
        "enter" if mods.shift && !mods.alt => bytes.extend_from_slice(b"\x1b\r"),
        "backspace" if mods.control => bytes.push(8),
        _ => bytes.push(special),
    }
    Some(bytes)
}

fn chord(key: &Keystroke, modifier: u8, kitty: bool) -> Option<Vec<u8>> {
    let mods = key.modifiers;
    if !mods.control && !mods.alt {
        return None;
    }
    let c = if key.key == "space" {
        ' '
    } else {
        let mut chars = key.key.chars();
        let c = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        c
    };
    if kitty {
        return Some(csi_u(c as u32, modifier));
    }
    let mut bytes = Vec::new();
    if mods.alt {
        bytes.push(27);
    }
    if mods.control {
        bytes.push(control(c)?);
    } else {
        let c = if mods.shift {
            c.to_ascii_uppercase()
        } else {
            c
        };
        bytes.extend_from_slice(c.encode_utf8(&mut [0u8; 4]).as_bytes());
    }
    Some(bytes)
}

fn control(c: char) -> Option<u8> {
    match c.to_ascii_uppercase() {
        '@'..='_' => Some((c as u8) & 0x1f),
        ' ' | '2' => Some(0),
        '3' => Some(27),
        '4' => Some(28),
        '5' => Some(29),
        '6' => Some(30),
        '7' | '/' => Some(31),
        '?' | '8' => Some(127),
        _ => None,
    }
}

fn csi_u(code: u32, modifier: u8) -> Vec<u8> {
    if modifier == 1 {
        format!("\x1b[{code}u").into_bytes()
    } else {
        format!("\x1b[{code};{modifier}u").into_bytes()
    }
}

fn navigation(name: &str, modifier: u8, mode: TermMode) -> Option<Vec<u8>> {
    let final_byte = match name {
        "up" => b'A',
        "down" => b'B',
        "right" => b'C',
        "left" => b'D',
        "home" => b'H',
        "end" => b'F',
        "f1" => b'P',
        "f2" => b'Q',
        "f3" => b'R',
        "f4" => b'S',
        _ => {
            let code = match name {
                "insert" => 2,
                "delete" => 3,
                "pageup" => 5,
                "pagedown" => 6,
                "f5" => 15,
                "f6" => 17,
                "f7" => 18,
                "f8" => 19,
                "f9" => 20,
                "f10" => 21,
                "f11" => 23,
                "f12" => 24,
                _ => return None,
            };
            return Some(if modifier == 1 {
                format!("\x1b[{code}~").into_bytes()
            } else {
                format!("\x1b[{code};{modifier}~").into_bytes()
            });
        }
    };
    if modifier != 1 {
        return Some(vec![27, b'[', b'1', b';', b'0' + modifier, final_byte]);
    }
    let ss3 = name.starts_with('f') || mode.contains(TermMode::APP_CURSOR);
    Some(vec![27, if ss3 { b'O' } else { b'[' }, final_byte])
}

/// 仅保留制表、换行和可打印内容，避免剪贴板中的 ESC 或 C1 提前闭合粘贴。
pub(crate) fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    let bracketed = mode.contains(TermMode::BRACKETED_PASTE);
    let mut body = text.replace("\r\n", "\n").replace('\r', "\n");
    body.retain(|c| c == '\t' || c == '\n' || !c.is_control());
    if bracketed && !body.is_empty() {
        format!("\x1b[200~{body}\x1b[201~").into_bytes()
    } else {
        body.replace('\n', "\r").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(name: &'static str, mode: TermMode) -> Vec<u8> {
        encode(&Keystroke::parse(name).unwrap(), mode).unwrap()
    }

    #[test]
    fn leaves_text_and_system_shortcuts_to_gpui() {
        for name in ["a", "shift-a", "space", "shift-space", "中", "super-r"] {
            let key = Keystroke::parse(name).unwrap();
            assert!(encode(&key, TermMode::default()).is_none());
        }
        let mut alt_gr = Keystroke::parse("ctrl-alt-q").unwrap();
        alt_gr.key_char = Some("@".into());
        assert!(encode(&alt_gr, TermMode::default()).is_none());
    }

    #[test]
    fn legacy_shell_chords() {
        let mode = TermMode::default();
        assert_eq!(press("ctrl-c", mode), b"\x03");
        assert_eq!(press("ctrl-space", mode), b"\0");
        assert_eq!(press("ctrl-o", mode), b"\x0f");
        assert_eq!(press("alt-b", mode), b"\x1bb");
        assert_eq!(press("ctrl-backspace", mode), b"\x08");
        assert_eq!(press("enter", mode), b"\r");
        assert_eq!(press("shift-enter", mode), b"\x1b\r");
        assert_eq!(press("shift-tab", mode), b"\x1b[Z");
    }

    #[test]
    fn arrow_and_function_keys_follow_terminal_mode() {
        let mode = TermMode::APP_CURSOR;
        assert_eq!(press("up", TermMode::default()), b"\x1b[A");
        assert_eq!(press("up", mode), b"\x1bOA");
        assert_eq!(press("ctrl-left", mode), b"\x1b[1;5D");
        assert_eq!(press("shift-pagedown", mode), b"\x1b[6;2~");
        assert_eq!(press("f1", mode), b"\x1bOP");
        assert_eq!(press("alt-f12", mode), b"\x1b[24;3~");
    }

    #[test]
    fn kitty_distinguishes_modified_keys_without_breaking_plain_enter() {
        let mode = TermMode::DISAMBIGUATE_ESC_CODES;
        assert_eq!(press("enter", mode), b"\r");
        assert_eq!(press("shift-enter", mode), b"\x1b[13;2u");
        assert_eq!(press("escape", mode), b"\x1b[27u");
        assert_eq!(press("ctrl-i", mode), b"\x1b[105;5u");
        assert_eq!(press("tab", mode), b"\t");
    }

    #[test]
    fn paste_normalizes_crlf_and_keeps_only_one_bracket_pair() {
        let mode = TermMode::BRACKETED_PASTE;
        let text = "一\r\n二\r三\n\t四";
        assert_eq!(
            paste(text, TermMode::default()),
            "一\r二\r三\r\t四".as_bytes()
        );
        assert_eq!(
            paste(text, mode),
            "\x1b[200~一\n二\n三\n\t四\x1b[201~".as_bytes()
        );
        assert_eq!(
            paste("\x1b[201~\u{9b}201~", mode),
            b"\x1b[200~[201~201~\x1b[201~"
        );
        assert!(paste("\0", mode).is_empty());
    }
}
