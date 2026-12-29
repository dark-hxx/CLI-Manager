use super::*;
use process::Runs;
use record::{Body, Item, Log};
use serde_json::{Value, json};

const ID: &str = "12345678-1234-1234-1234-123456789abc";

fn snapshot(rows: &[Value]) -> Snapshot {
    let mut log = Log::default();
    for row in rows {
        log.read(Tool::Claude, ID, row.to_string().as_bytes());
    }
    let rows = timeline::rows(&log.items);
    Snapshot {
        rounds: timeline::rounds(&log.items, &rows).into(),
        tasks: log.tasks.as_slice().into(),
        rows: rows.into(),
        items: log.items.as_slice().into(),
        progress: log.progress,
        model: None,
        effort: None,
        usage: None,
        sent: log.sent,
        limited: false,
        more: false,
    }
}

fn prompt(at: &str, text: &str) -> Value {
    json!({"type":"user","timestamp":at,"message":{"role":"user","content":text}})
}

fn reply(at: &str, text: &str) -> Value {
    json!({"type":"assistant","timestamp":at,"message":{"role":"assistant",
        "stop_reason":"end_turn","content":[{"type":"text","text":text}]}})
}

const START: &str = "2026-12-28T01:00:00Z";
const LATER: &str = "2026-12-28T01:00:09Z";

fn millis(at: &str) -> i64 {
    at.parse::<jiff::Timestamp>().unwrap().as_millisecond()
}

#[test]
fn submitted_text_never_runs_line_by_line() {
    let both = "一\r\n二\u{1b}[201~";
    assert_eq!(
        encode(both, TermMode::BRACKETED_PASTE),
        "\u{1b}[200~一\n二[201~\u{1b}[201~".as_bytes()
    );
    let plain = encode(both, TermMode::NONE);
    assert_eq!(plain, "一\n二[201~".as_bytes());
    assert!(!plain.contains(&b'\r'));
}

#[test]
fn only_real_commands_are_typed_instead_of_pasted() {
    for text in ["/compact", " /model ", "/review src/main.rs", "/my:cmd-2 x"] {
        assert!(command(text), "{text}");
    }
    for text in [
        "/data/demo/src",
        "/",
        "/ 说明",
        "先 /compact",
        "/a\nb",
        "/图片",
    ] {
        assert!(!command(text), "{text}");
    }
    assert_eq!(typed(" /model ", TermMode::BRACKETED_PASTE), b"/model");
    assert_eq!(
        typed("/model --reasoning=high", TermMode::BRACKETED_PASTE),
        b"\x1b[200~/model --reasoning=high\x1b[201~"
    );
    assert_eq!(
        typed("/data/x", TermMode::BRACKETED_PASTE),
        b"\x1b[200~/data/x\x1b[201~"
    );
}

#[test]
fn a_cli_that_has_not_started_yet_is_not_taken_for_one_that_quit() {
    let secs = Duration::from_secs;
    let mut view = View::new();
    // 终端刚打开，只有 Shell。
    assert!(!view.observe(Runs::Nothing, secs(2)) && view.alive);
    assert!(!view.observe(Runs::Own, secs(5)) && view.alive);
    // 见过它之后再消失，才是退出了。
    assert!(view.observe(Runs::Nothing, secs(6)) && !view.alive);
    assert!(view.observe(Runs::Host(1), secs(60)) && view.alive);
    // 改跑别的 CLI，等于这个已经退出。
    assert!(view.observe(Runs::Other(Tool::Grok), secs(70)) && !view.alive);
    // 一直没启动起来，等够了就照实说。
    let mut view = View::new();
    assert!(view.observe(Runs::Nothing, BOOT) && !view.alive);
}

#[test]
fn the_model_stays_on_screen_while_codex_plays_its_animation() {
    let footer = |model: &str, effort: &str, context| Screen {
        ready: true,
        engine: Some(screen::Engine {
            model: model.into(),
            effort: Some(effort.into()),
        }),
        context,
        ..Default::default()
    };
    let hidden = Screen {
        ready: true,
        ..Default::default()
    };
    let mut view = View::new();
    let mut read = |mut screen: Screen| {
        view.keep_footer(&mut screen);
        let effort = screen.engine.and_then(|engine| engine.effort);
        (effort, screen.context)
    };
    assert_eq!(read(hidden.clone()), (None, None));
    let high = (Some("high".to_owned()), Some(3));
    assert_eq!(read(footer("Astra", "high", Some(3))), high);
    assert_eq!(read(hidden.clone()), high);
    // 菜单占用状态行时不补，免得菜单上方还能点模型。
    let menu = Screen {
        menu: screen::read(Tool::Codex, &["› 1. A".into(), "  2. B".into()], 0).menu,
        ..Default::default()
    };
    assert!(menu.menu.is_some());
    assert_eq!(read(menu), (None, None));
    let ultra = (Some("ultra".to_owned()), Some(3));
    assert_eq!(read(footer("Astra", "ultra", None)), ultra);
    assert_eq!(read(hidden), ultra);
}

#[test]
fn a_choice_moves_from_the_current_row_then_confirms_once() {
    let answer = |from, to, mode| [moves(from, to, mode), enter(mode)].concat();
    assert_eq!(answer(0, 2, TermMode::NONE), b"\x1b[B\x1b[B\r");
    assert_eq!(answer(2, 1, TermMode::APP_CURSOR), b"\x1bOA\r");
    assert_eq!(answer(1, 1, TermMode::NONE), b"\r");
    assert_eq!(enter(TermMode::DISAMBIGUATE_ESC_CODES), b"\r");
    assert_eq!(enter(TermMode::REPORT_ALL_KEYS_AS_ESC), b"\x1b[13u");
}

#[test]
fn busy_needs_fresh_evidence_from_this_run() {
    let mut view = View::new();
    // 记录还没出现时只看 Hook 与屏幕。
    assert!(!view.busy(0, None));
    assert!(view.busy(0, Some(Event::Running)));
    view.snapshot = Some(snapshot(&[prompt(LATER, "修一下")]));
    assert!(view.busy(millis(START), None));
    // 续聊前就停在半轮的旧记录不算在工作。
    assert!(!view.busy(millis(LATER) + 1, None));
    // 中断后 CLI 不一定再写记录，以 Hook 为准。
    for event in [Event::Finished, Event::Failure, Event::Interrupted] {
        assert!(!view.busy(millis(START), Some(event)));
    }
    view.screen.busy = true;
    assert!(view.busy(millis(LATER) + 1, None));
    view.screen.menu = Some(screen::Menu {
        context: String::new(),
        title: "?".into(),
        choices: Vec::new(),
        selected: 0,
        levels: Vec::new(),
        level: 0,
    });
    assert!(!view.busy(millis(START), None));
    // Antigravity 中断后不写记录，以画面为准。
    view.screen = Screen {
        idle: true,
        ..Default::default()
    };
    assert!(!view.busy(millis(START), None));
    view.screen = Screen {
        busy: true,
        ..Default::default()
    };
    view.alive = false;
    assert!(!view.busy(millis(START), None));
}

#[test]
fn a_confirmed_message_leaves_the_pending_bubble() {
    let mut view = View::new();
    view.accept(snapshot(&[prompt(START, "一"), reply(START, "好")]));
    view.pending = Some(Pending {
        text: "二".into(),
        since: Instant::now(),
        sent: 1,
    });
    view.accept(snapshot(&[prompt(START, "一"), reply(START, "好")]));
    assert!(view.pending.is_some());
    view.accept(snapshot(&[
        prompt(START, "一"),
        reply(START, "好"),
        prompt(LATER, "二"),
    ]));
    assert!(view.pending.is_none());
    assert_eq!(view.list.item_count(), 3);
}

#[test]
fn new_rows_only_replace_the_changed_tail() {
    let mut first = snapshot(&[prompt(START, "一"), reply(START, "好")]);
    let mut view = View::new();
    view.accept(first.clone());
    view.list.set_follow_mode(FollowMode::Normal);
    view.list.scroll_to(gpui::ListOffset {
        item_ix: 0,
        offset_in_item: px(7.),
    });
    let mut items = first.items.to_vec();
    items.push(Arc::new(Item {
        id: 9,
        at: None,
        body: Body::Prompt {
            text: "二".into(),
            images: 0,
            inserted: false,
        },
    }));
    first.rows = timeline::rows(&items).into();
    first.items = items.into();
    view.accept(first);
    assert_eq!(view.list.item_count(), 3);
    let top = view.list.logical_scroll_top();
    assert_eq!((top.item_ix, top.offset_in_item), (0, px(7.)));
}

#[test]
fn switching_sessions_drops_the_old_content_but_keeps_the_draft() {
    let source = |id: &str| Source {
        tool: Tool::Claude,
        root: Default::default(),
        cwd: Default::default(),
        parent: id.into(),
        file: Default::default(),
    };
    let mut view = View::new();
    assert!(view.retarget(Some(source("a"))));
    view.accept(snapshot(&[prompt(START, "一")]));
    view.composer.insert("草稿");
    view.folds.insert((Fold::Turn, 1), true);
    assert!(!view.retarget(Some(source("a"))));
    assert!(view.snapshot.is_some());
    assert!(view.retarget(Some(source("b"))));
    assert!(view.snapshot.is_none() && view.folds.is_empty());
    assert_eq!(view.list.item_count(), 0);
    assert_eq!(view.composer.text(), "草稿");
    // `/clear` 之后立刻空下来，记着离开的是哪一份。
    view.accept(snapshot(&[prompt(START, "二")]));
    view.found = view.source.clone();
    view.leave();
    assert!(view.source.is_none() && view.found.is_none() && view.snapshot.is_none());
    assert_eq!(view.left, ["b"]);
    assert!(anew("/clear ") && !anew("/compact") && !anew("clear"));
}

#[test]
fn antigravity_gets_each_picture_as_a_paste_of_its_own() {
    let text = r#"看看 "C:\temp\a 1.png"  "/tmp/b.JPG" 这两张，还有 "src/logo.png""#;
    let parts = pieces(Tool::Agy, text);
    assert_eq!(
        parts,
        [
            "看看 ",
            r#""C:\temp\a 1.png""#,
            r#""/tmp/b.JPG""#,
            r#" 这两张，还有 "src/logo.png""#
        ]
    );
    let marks: Vec<_> = parts.iter().map(|piece| picture(piece)).collect();
    assert_eq!(marks, [false, true, true, false]);
    assert_eq!(pieces(Tool::Codex, text), [text]);
    assert_eq!(pieces(Tool::Agy, "你好"), ["你好"]);
}
