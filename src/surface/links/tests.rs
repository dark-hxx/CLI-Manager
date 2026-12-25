use super::*;
use alacritty_terminal::{event::VoidListener, grid::Scroll, term::Config, vte::ansi::Processor};

fn terminal(cols: u16, text: &str) -> (Geometry, Term<VoidListener>) {
    let geo = Geometry::from_cell(
        Bounds::new(
            point(px(70.), px(30.)),
            size(px(f32::from(cols) * 8.), px(47.)),
        ),
        8.,
        14.,
        "Consolas".into(),
        crate::settings::Appearance::default().terminal_palette(false),
    );
    let mut term = Term::new(Config::default(), &geo.size, VoidListener);
    let mut parser: Processor = Processor::new();
    parser.advance(&mut term, text.as_bytes());
    (geo, term)
}

#[test]
fn markdown_url_tracks_scrollback_and_excludes_punctuation() {
    let (geo, mut term) = terminal(
        20,
        "见：[文档](https://example.org/a_(b)?x=1#here)。\r\nnext\r\nlast",
    );
    term.scroll_display(Scroll::Top);
    let start = geo.pos(11, 0);
    let link = at(&term, &geo, start).unwrap();
    assert_eq!(link.url.as_str(), "https://example.org/a_(b)?x=1#here");
    assert_eq!(at(&term, &geo, geo.pos(0, 1)), Some(link));
    assert_eq!(highlight(&term, &geo, start).lines.len(), 3);
    assert!(at(&term, &geo, geo.pos(10, 0)).is_none());
    assert!(at(&term, &geo, geo.pos(5, 2)).is_none());
    assert!(at(&term, &geo, geo.pos(20, 0)).is_none());
    term.scroll_display(Scroll::Bottom);
    assert!(at(&term, &geo, start).is_none());
}

#[test]
fn osc8_target_on_a_wide_label_wins_and_unsafe_schemes_never_fall_back() {
    let (geo, term) = terminal(
        60,
        "\x1b]8;id=abc;https://example.org/guide\x1b\\打开 Docs\x1b]8;;\x1b\\ plain\r\n\
        \x1b]8;;file:///tmp/info\x07https://other.example\x1b]8;;\x07",
    );
    for col in [0, 1, 3, 4, 8] {
        assert_eq!(
            at(&term, &geo, geo.pos(col, 0)).unwrap().url.as_str(),
            "https://example.org/guide"
        );
    }
    assert!(at(&term, &geo, geo.pos(9, 0)).is_none());
    assert!(at(&term, &geo, geo.pos(5, 1)).is_none());
}

#[test]
fn independent_urls_hidden_cells_and_hard_line_breaks() {
    let (geo, term) = terminal(
        64,
        "看：HTTP://localhost:3000/，https://example.org/中文。\r\nfoo\r\n\x1b[8mhttps://hidden.example",
    );
    assert_eq!(
        at(&term, &geo, geo.pos(5, 0)).unwrap().url.as_str(),
        "http://localhost:3000/"
    );
    assert_eq!(
        at(&term, &geo, geo.pos(30, 0)).unwrap().url.as_str(),
        "https://example.org/%E4%B8%AD%E6%96%87"
    );
    assert!(at(&term, &geo, geo.pos(4, 2)).is_none());
    for invalid in [
        "javascript:foo",
        "https:///x",
        "file://host/foo",
        "https://user@host/",
        "https://a\nb/",
        "http://",
    ] {
        assert!(web_url(invalid).is_none());
    }
}

#[test]
fn opening_requires_a_modifier_and_dragging_back_does_not_rearm() {
    assert!(!shortcut(Modifiers::default()));
    assert!(shortcut(Modifiers {
        control: true,
        ..Default::default()
    }));
    assert!(!shortcut(Modifiers {
        control: true,
        shift: true,
        ..Default::default()
    }));
    assert_eq!(
        shortcut(Modifiers {
            platform: true,
            ..Default::default()
        }),
        cfg!(target_os = "macos")
    );
    let (geo, term) = terminal(40, "https://example.org");
    let pos = geo.pos(1, 0);
    let mut gesture = Gesture {
        id: 1,
        link: Some((pos, at(&term, &geo, pos).unwrap())),
    };
    gesture.moved(geo.pos(4, 0));
    gesture.moved(pos);
    assert!(gesture.link.is_none());
}
