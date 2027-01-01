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
    at(term, geo, pos, Some(Path::new("")), None)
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
        highlight(&term, &geo, start, Some(Path::new("")), None)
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
        single: None,
    };
    for (col, row) in [(1, 0), (6, 0), (5, 1)] {
        assert_eq!(
            link_at(&term, &geo, geo.pos(col, row)).unwrap().target,
            expected
        );
    }
    assert_eq!(
        highlight(&term, &geo, geo.pos(5, 1), Some(Path::new("")), None)
            .lines
            .len(),
        2
    );
    assert_eq!(
        link_at(&term, &geo, geo.pos(1, 2)).unwrap().target,
        Target::File {
            path: r"F:\a b\c.rs".into(),
            line: Some(9),
            single: None,
        }
    );
}

#[cfg(windows)]
#[test]
fn output_from_another_machine_only_links_to_the_web() {
    let (geo, term) = terminal(
        40,
        "F:\\src\\a.rs https://example.org/a\r\n\x1b]8;;file:///F:/b.rs\x07open\x1b]8;;\x07",
    );
    let remote = |col, row| at(&term, &geo, geo.pos(col, row), None, None);
    assert!(link_at(&term, &geo, geo.pos(3, 0)).is_some());
    assert!(link_at(&term, &geo, geo.pos(1, 1)).is_some());
    assert_eq!(remote(3, 0), None);
    assert_eq!(remote(1, 1), None);
    assert!(
        highlight(&term, &geo, geo.pos(3, 0), None, None)
            .lines
            .is_empty()
    );
    assert_eq!(remote(16, 0).unwrap().web(), "https://example.org/a");
}

#[cfg(windows)]
#[test]
fn wsl_output_opens_files_in_the_session_distribution() {
    crate::wsl::mounts::fixture();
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

#[test]
fn urls_broken_by_the_cli_are_joined_from_either_row() {
    // Claude Code 101 列的真实断行。
    let url = "https://www.google.com/search?q=site%3Acode.claude.com%2Fdocs%2Fen%2Fagent-teams+SendMessage+Claude+Code";
    let (first, rest) = url.split_at(url.find("Fagent").unwrap());
    let (geo, term) = terminal(
        101,
        &format!("  - 关于 SendMessage 的搜索入口 ({first}\r\n    {rest})\r\n  后文"),
    );
    let pick = |col, row| link_at(&term, &geo, geo.pos(col, row));
    for (col, row) in [(33, 0), (100, 0), (4, 1), (39, 1)] {
        assert_eq!(pick(col, row).unwrap().web(), url, "{col},{row}");
    }
    for (col, row) in [(32, 0), (3, 1), (40, 1), (3, 2)] {
        assert!(pick(col, row).is_none(), "{col},{row}");
    }
    // 下划线跳过第二行的缩进。
    assert_eq!(
        highlight(&term, &geo, geo.pos(4, 1), Some(Path::new("")), None).lines,
        [geo.cells(33, 0, 68), geo.cells(4, 1, 36)]
    );
}

#[test]
fn rows_of_one_osc8_link_are_highlighted_together() {
    let row = |text| format!("\x1b]8;id=a;https://example.org/ab\x07{text}\x1b]8;;\x07");
    let other = "\x1b]8;id=b;https://example.org/ab\x07other\x1b]8;;\x07";
    let (geo, term) = terminal(
        20,
        &format!("见 {}\r\n  {}\r\n  {other}", row("first"), row("rest")),
    );
    let lines =
        |col, row| highlight(&term, &geo, geo.pos(col, row), Some(Path::new("")), None).lines;
    let both = [geo.cells(3, 0, 5), geo.cells(2, 1, 4)];
    assert_eq!(lines(4, 0), both);
    assert_eq!(lines(3, 1), both);
    assert_eq!(lines(3, 2), [geo.cells(2, 2, 5)]);
}

#[test]
fn independent_rows_are_not_joined() {
    // 首行恰好写满 24 列。
    let first = "  https://example.org/abc";
    let first = &first[..24];
    for next in [
        "next",
        "  https://example.org/x",
        "  - item",
        "  2. item",
        "  │ cell",
        " less",
        "",
    ] {
        let (geo, term) = terminal(24, &format!("{first}\r\n{next}"));
        assert_eq!(
            link_at(&term, &geo, geo.pos(5, 0)).unwrap().web(),
            "https://example.org/ab",
            "{next}"
        );
    }
    // 没有写满时不拼接；`/` 后放得下的内容也不是被迫断行。
    for first in ["  https://example.org/a", "  https://example.org/"] {
        let (geo, term) = terminal(30, &format!("{first}\r\n  bc"));
        assert_eq!(
            link_at(&term, &geo, geo.pos(5, 0)).unwrap().web(),
            first.trim()
        );
        assert!(link_at(&term, &geo, geo.pos(3, 1)).is_none());
    }
}

#[cfg(windows)]
#[test]
fn paths_broken_by_the_cli_keep_a_single_row_fallback() {
    let cwd = Path::new(r"F:\p");
    let pick = |cols, text: &str, col, row| {
        let (geo, term) = terminal(cols, text);
        at(&term, &geo, geo.pos(col, row), Some(cwd), None).map(|link| link.target)
    };
    let file = |path: &str, line, single: Option<&str>| {
        Some(Target::File {
            path: path.into(),
            line,
            single: single.map(|path| (path.into(), None)),
        })
    };
    // Claude Code：写满后断开，行号落在下一行。
    let text = "  - 文件 F:\\a\\项目\\long\\tes\r\n    ts.rs:315 后文";
    let full = r"F:\a\项目\long\tests.rs";
    assert_eq!(
        pick(27, text, 12, 0),
        file(full, Some(315), Some(r"F:\a\项目\long\tes"))
    );
    assert_eq!(pick(27, text, 5, 1), file(full, Some(315), None));
    assert_eq!(pick(27, text, 15, 1), None);
    // 宽字符放不下时最后一列留空。
    let text = "  F:\\a\\bc\\项\r\n  目\\a.rs";
    assert_eq!(
        pick(13, text, 5, 0),
        file(r"F:\a\bc\项目\a.rs", None, Some(r"F:\a\bc\项"))
    );
    // Codex：在 `-` 和 `/` 后提前断开。
    let text = "  • 文件 F:\\github\\CLI-\r\n    Manager\\src\\a.rs:3";
    assert_eq!(
        pick(30, text, 12, 0),
        file(
            r"F:\github\CLI-Manager\src\a.rs",
            Some(3),
            Some(r"F:\github\CLI-")
        )
    );
    let text = "  路径 src/nested/module/\r\n  tests.rs:42 结束";
    assert_eq!(
        pick(30, text, 3, 1),
        file(r"F:\p\src\nested\module\tests.rs", Some(42), None)
    );
    // 相邻的独立路径：拼接结果打不开时，保留各自的单行路径。
    let text = "  src/a.rs\r\n  src/b.rs";
    assert_eq!(
        pick(10, text, 4, 0),
        file(r"F:\p\src\a.rssrc\b.rs", None, Some(r"F:\p\src\a.rs"))
    );
    assert_eq!(pick(11, text, 4, 0), file(r"F:\p\src\a.rs", None, None));
}
