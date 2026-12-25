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

fn link_at(term: &Term<VoidListener>, geo: &Geometry, pos: Point<Pixels>) -> Option<Link> {
    at(term, geo, pos, Path::new(""), None)
}

impl Link {
    fn web(&self) -> &str {
        match &self.target {
            Target::Web(url) => url.as_str(),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn markdown_url_tracks_scrollback_and_excludes_punctuation() {
    let (geo, mut term) = terminal(
        20,
        "见：[文档](https://example.org/a_(b)?x=1#here)。\r\nnext\r\nlast",
    );
    term.scroll_display(Scroll::Top);
    let start = geo.pos(11, 0);
    let link = link_at(&term, &geo, start).unwrap();
    assert_eq!(link.web(), "https://example.org/a_(b)?x=1#here");
    assert_eq!(link_at(&term, &geo, geo.pos(0, 1)), Some(link));
    assert_eq!(
        highlight(&term, &geo, start, Path::new(""), None)
            .lines
            .len(),
        3
    );
    assert!(link_at(&term, &geo, geo.pos(10, 0)).is_none());
    assert!(link_at(&term, &geo, geo.pos(5, 2)).is_none());
    assert!(link_at(&term, &geo, geo.pos(20, 0)).is_none());
    term.scroll_display(Scroll::Bottom);
    assert!(link_at(&term, &geo, start).is_none());
}

#[test]
fn osc8_target_on_a_wide_label_wins_and_unsafe_schemes_never_fall_back() {
    let (geo, term) = terminal(
        60,
        "\x1b]8;id=abc;https://example.org/guide\x1b\\打开 Docs\x1b]8;;\x1b\\ plain\r\n\
        \x1b]8;;file://server/share/info\x07https://other.example\x1b]8;;\x07",
    );
    for col in [0, 1, 3, 4, 8] {
        assert_eq!(
            link_at(&term, &geo, geo.pos(col, 0)).unwrap().web(),
            "https://example.org/guide"
        );
    }
    assert!(link_at(&term, &geo, geo.pos(9, 0)).is_none());
    assert!(link_at(&term, &geo, geo.pos(5, 1)).is_none());
}

#[test]
fn independent_urls_hidden_cells_and_hard_line_breaks() {
    let (geo, term) = terminal(
        64,
        "看：HTTP://localhost:3000/，https://example.org/中文。\r\nfoo\r\n\x1b[8mhttps://hidden.example",
    );
    assert_eq!(
        link_at(&term, &geo, geo.pos(5, 0)).unwrap().web(),
        "http://localhost:3000/"
    );
    assert_eq!(
        link_at(&term, &geo, geo.pos(30, 0)).unwrap().web(),
        "https://example.org/%E4%B8%AD%E6%96%87"
    );
    assert!(link_at(&term, &geo, geo.pos(4, 2)).is_none());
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
        link: Some((pos, link_at(&term, &geo, pos).unwrap())),
    };
    gesture.moved(geo.pos(4, 0));
    gesture.moved(pos);
    assert!(gesture.link.is_none());
}

#[cfg(windows)]
#[test]
fn local_paths_from_command_output_keep_their_target_and_line() {
    let cwd = Path::new(r"F:\项目 1");
    let full = r"F:\github\cli-m\setup.exe";
    let spaced = r"F:\CLI-Manager (GPUI)\cli-manager.exe";
    for (text, pick, path, line) in [
        (r"Path : F:\github\cli-m\setup.exe", "setup", full, None),
        (r"见F:\github\cli-m\setup.exe。", "github", full, None),
        (
            r#"-File "F:\CLI-Manager (GPUI)\cli-manager.exe" -x"#,
            "GPUI",
            spaced,
            None,
        ),
        (
            "  --> src/main.rs:12:5",
            "main",
            r"F:\项目 1\src\main.rs",
            Some(12),
        ),
        (
            "src/main.rs:7:use foo;",
            "src",
            r"F:\项目 1\src\main.rs",
            Some(7),
        ),
        ("(../a/b.ts(3,9))", "b.ts", r"F:\a\b.ts", Some(3)),
        (
            "--file=app/[id]/page.tsx,",
            "page",
            r"F:\项目 1\app\[id]\page.tsx",
            None,
        ),
        ("F:/x/说明.md#L4", "说明", r"F:\x\说明.md", Some(4)),
        (
            "/f/work/code/rust/CLI-Manager",
            "work",
            r"F:\work\code\rust\CLI-Manager",
            None,
        ),
        ("(/c/x/a.rs:12:5)", "a.rs", r"C:\x\a.rs", Some(12)),
        ("cat '/f/my dir/a.rs'", "dir", r"F:\my dir\a.rs", None),
    ] {
        let found = path::find(text, text.find(pick).unwrap(), cwd, None)
            .unwrap_or_else(|| panic!("{text}"));
        assert_eq!(
            (found.path.as_path(), found.line),
            (Path::new(path), line),
            "{text}"
        );
    }
    for (text, pick) in [
        ("and/or", "or"),
        ("v1/2.0", "2.0"),
        ("https://user@host/a.rs", "a.rs"),
        (r"\\server\share\a.rs", "a.rs"),
        (r"\\?\C:\a.rs", "?"),
        (r"C:\a.txt:stream", "stream"),
        ("src/*.rs", "rs"),
        ("/usr/bin/a.rs", "a.rs"),
        ("//f/share/a.rs", "a.rs"),
        ("/f/", "f"),
        ("cargo test src/a.rs", "test"),
        ("\"cargo run src/a.rs\"", "run"),
    ] {
        assert!(
            path::find(text, text.find(pick).unwrap(), cwd, None).is_none(),
            "{text}"
        );
    }
}

#[cfg(windows)]
#[test]
fn wrapped_paths_and_file_uris_are_clickable() {
    let (geo, term) = terminal(
        20,
        "\"F:\\my dir\\scripts\\package.ps1\"\r\n\x1b]8;;file:///F:/a%20b/c.rs#L9\x07open\x1b]8;;\x07",
    );
    let expected = Target::File {
        path: r"F:\my dir\scripts\package.ps1".into(),
        line: None,
    };
    for (col, row) in [(1, 0), (6, 0), (5, 1)] {
        assert_eq!(
            link_at(&term, &geo, geo.pos(col, row)).unwrap().target,
            expected
        );
    }
    assert_eq!(
        highlight(&term, &geo, geo.pos(5, 1), Path::new(""), None)
            .lines
            .len(),
        2
    );
    assert_eq!(
        link_at(&term, &geo, geo.pos(1, 2)).unwrap().target,
        Target::File {
            path: r"F:\a b\c.rs".into(),
            line: Some(9)
        }
    );
}

#[cfg(windows)]
#[test]
fn wsl_output_opens_files_in_the_session_distribution() {
    use crate::wsl::Place;
    let cwd = Path::new(r"\\wsl.localhost\Debian\srv\app");
    let place = Place::of(cwd).unwrap();
    for (text, pick, path, line) in [
        (
            "at /srv/app/src/a.rs:12",
            "a.rs",
            r"\\wsl.localhost\Debian\srv\app\src\a.rs",
            Some(12),
        ),
        (
            "src/a.rs:3",
            "a.rs",
            r"\\wsl.localhost\Debian\srv\app\src\a.rs",
            Some(3),
        ),
        (
            "'/home/a b/x.rs'",
            "x.rs",
            r"\\wsl.localhost\Debian\home\a b\x.rs",
            None,
        ),
        ("/mnt/d/x/a.rs", "a.rs", r"D:\x\a.rs", None),
        (
            "/c/x/a.rs",
            "a.rs",
            r"\\wsl.localhost\Debian\c\x\a.rs",
            None,
        ),
    ] {
        let found = path::find(text, text.find(pick).unwrap(), cwd, Some(&place))
            .unwrap_or_else(|| panic!("{text}"));
        assert_eq!(
            (found.path.as_path(), found.line),
            (Path::new(path), line),
            "{text}"
        );
    }
    for text in ["~/a.rs", r"\\server\share\a.rs", "../../../a.rs"] {
        let at = text.find("a.rs").unwrap();
        let found = path::find(text, at, cwd, Some(&place));
        assert!(
            found.is_none_or(|f| f.path.starts_with(r"\\wsl.localhost\Debian")),
            "{text}"
        );
    }
}
