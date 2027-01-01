use super::*;
use crate::cli::{
    adapter,
    log::{Item, Log},
    screen::Menu,
};
use process::Runs;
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
        active: log.active,
        set: log.set,
        model: log.model.clone(),
        effort: log.effort.clone(),
        usage: None,
        speed: log.speed,
        last_turn_ms: log.last_turn_ms,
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
fn pasted_parts_are_sent_apart_from_what_was_typed() {
    let mode = TermMode::BRACKETED_PASTE;
    let claude = cli::adapter(Tool::Claude).unwrap();
    let codex = cli::adapter(Tool::Codex).unwrap();
    let log = "! 出错\n一\n二\n三\n四";
    let text = format!("看这个\n{log}\n然后修好");
    let from = "看这个\n".len();
    let paste = from..from + log.len();
    let sent = pieces(claude, &text, std::slice::from_ref(&paste));
    let shown: Vec<_> = sent.iter().map(|p| (p.text.as_str(), p.pasted)).collect();
    assert_eq!(
        shown,
        [("看这个\n", false), (log, true), ("\n然后修好", false)]
    );
    assert_eq!(sent[1].bytes(claude, mode), encode(log, mode));
    // 单独一段「!」开头的粘贴，前面补空格，CLI 才不会拿去执行。
    let alone = pieces(codex, log, std::slice::from_ref(&(0..log.len())));
    assert_eq!(alone.len(), 1);
    assert_eq!(alone[0].text, format!(" {log}"));
    // 贴上来的日志里有图片路径，不会变成附件。
    let shot = "\"/tmp/a.png\"\n一\n二\n三";
    assert_eq!(
        pieces(codex, shot, std::slice::from_ref(&(0..shot.len()))).len(),
        1
    );

    // 手写的长文字拆成小段，拼回来一字不差；只有 Claude Code 需要。
    let essay = format!(
        "{}\n\n\n{}",
        "第一点\n第二点\n第三点\n第四点",
        "字".repeat(900)
    );
    let parts = chunks(&essay);
    assert_eq!(parts.concat(), essay);
    for part in &parts {
        assert!(!part.is_empty() && !cli::lengthy(part), "{part}");
        assert!(part.matches('\n').count() <= 2 && part.chars().count() <= 400);
    }
    let typed = |cli: &'static dyn cli::Cli| {
        let sent = pieces(cli, &essay, &[]);
        assert_eq!(sent.len(), 1);
        String::from_utf8(sent[0].bytes(cli, mode)).unwrap()
    };
    assert_eq!(typed(claude).matches("\x1b[200~").count(), parts.len());
    assert_eq!(typed(codex).matches("\x1b[200~").count(), 1);
    // 命令照旧逐字输入。
    assert_eq!(
        pieces(claude, "/clear", &[])[0].bytes(claude, mode),
        b"/clear"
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
        engine: Some(Engine {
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
        view.keep_footer(&mut screen, true);
        let effort = screen.engine.and_then(|engine| engine.effort);
        (effort, screen.context)
    };
    assert_eq!(read(hidden.clone()), (None, None));
    let high = (Some("high".to_owned()), Some(3));
    assert_eq!(read(footer("Astra", "high", Some(3))), high);
    assert_eq!(read(hidden.clone()), high);
    // 菜单占用状态行时不补，免得菜单上方还能点模型。
    let menu = Screen {
        menu: adapter(Tool::Codex)
            .unwrap()
            .screen(&["› 1. A".into(), "  2. B".into()], 0)
            .menu,
        ..Default::default()
    };
    assert!(menu.menu.is_some());
    assert_eq!(read(menu), (None, None));
    let ultra = (Some("ultra".to_owned()), Some(3));
    assert_eq!(read(footer("Astra", "ultra", None)), ultra);
    assert_eq!(read(hidden), ultra);
}

/// Claude Code 的强度只在刚启动时显示几秒，启动标题也会滚走。
#[test]
fn what_claude_said_at_startup_is_remembered() {
    let mut view = View::new();
    let mut read = |engine: Option<(&str, Option<&str>)>| {
        let mut screen = Screen {
            engine: engine.map(|(model, effort)| Engine {
                model: model.into(),
                effort: effort.map(Into::into),
            }),
            ..Default::default()
        };
        view.keep_footer(&mut screen, false);
        let engine = screen.engine?;
        Some((engine.model, engine.effort))
    };
    let some = |model: &str, effort: Option<&str>| Some((model.to_owned(), effort.map(Into::into)));
    assert_eq!(read(None), None);
    assert_eq!(
        read(Some(("Astra", Some("high")))),
        some("Astra", Some("high"))
    );
    assert_eq!(read(Some(("Astra", None))), some("Astra", Some("high")));
    assert_eq!(read(None), some("Astra", Some("high")));
    // 换了模型，原来的强度不一定还算数。
    assert_eq!(read(Some(("Haiku 5.5", None))), some("Haiku 5.5", None));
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
    view.screen.menu = Some(Menu {
        context: String::new(),
        title: "?".into(),
        choices: Vec::new(),
        selected: 0,
        levels: Vec::new(),
        level: 0,
    });
    assert!(!view.busy(millis(START), None));
    // 等待手动填写回答时也不算忙，即便日志仍停在工具调用中。
    view.screen.menu = None;
    view.screen.asking = Some(crate::cli::screen::Asking {
        context: String::new(),
        title: "用哪个？".into(),
        back: crate::cli::screen::Back::Escape,
    });
    assert!(!view.busy(millis(START), None));
    // 等待按键确认提示时同样不算忙，即便日志仍停在工具调用中。
    view.screen.asking = None;
    view.screen.confirm = Some(crate::cli::screen::Confirm {
        title: "Notice".into(),
        detail: "Detail".into(),
        hint: "enter to continue · esc to cancel".into(),
        cancelable: true,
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

/// 做到一半就关掉的会话：恢复后换模型、换强度会写下几行，不能因此当成还在工作。
#[test]
fn a_session_cut_short_is_idle_again_after_resuming() {
    let resumed = millis("2026-12-28T02:00:00Z");
    let local = |at: &str, text: &str| {
        json!({"type":"user","rowSource":"local","timestamp":at,
            "message":{"role":"user","content":text}})
    };
    let now = "2026-12-28T02:00:05Z";
    let mut rows = vec![
        prompt(START, "修一下"),
        json!({"type":"assistant","timestamp":LATER,"message":{"role":"assistant",
            "stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"Bash",
            "input":{"command":"sleep 60"}}]}}),
    ];
    let mut view = View::new();
    let mut busy = |rows: &[Value]| {
        view.snapshot = Some(snapshot(rows));
        view.busy(resumed, None)
    };
    assert!(!busy(&rows));
    rows.push(local(
        now,
        "<command-name>/effort</command-name>\n<command-args>high</command-args>",
    ));
    rows.push(local(
        now,
        "<local-command-stdout>Set effort level to high (saved as your default for new sessions): x</local-command-stdout>",
    ));
    assert!(!busy(&rows));
    // 真的开始新的一轮才算。
    rows.push(prompt("2026-12-28T02:00:09Z", "继续"));
    assert!(busy(&rows));
}

/// 工作途中换的强度从下一轮起算，这一轮剩下的回复不能把它改回去。
#[test]
fn only_a_later_turn_can_overrule_a_fresh_choice() {
    let chosen = millis("2026-12-28T01:00:05Z");
    let mut rows = vec![prompt(START, "一"), reply(LATER, "好")];
    assert!(!snapshot(&rows).answered_since(chosen));
    rows.push(prompt("2026-12-28T01:00:20Z", "二"));
    assert!(!snapshot(&rows).answered_since(chosen));
    rows.push(reply("2026-12-28T01:00:25Z", "好"));
    assert!(snapshot(&rows).answered_since(chosen));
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
            pictures: Vec::new(),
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
fn card_inline_input_activates_on_write_in_option_or_asking_state() {
    let mut view = View::new();
    let claude = adapter(Tool::Claude).unwrap();
    let menu_lines: Vec<String> = "你希望我接下来优先做什么?\n\n❯ 1. 修复问题\n  2. Type something else\n\nEnter to select · ↑/↓ to navigate · Esc to cancel\n"
        .lines()
        .map(str::to_owned)
        .collect();
    view.screen = claude.screen(&menu_lines, 2);
    assert!(view.screen.menu.is_some());
    assert!(view.menu_write_in().is_none());
    assert!(!view.card_input_active());
    // 选项移到 `Type something else` 后，卡片内输入框立刻激活。
    view.pick = Some(1);
    assert_eq!(view.menu_write_in(), Some((1, WriteIn::Inline)));
    assert!(view.card_input_active());
    // 切回普通选项后关闭卡片输入框，草稿在同题内仍保留。
    view.answer.insert("先补测试", 100);
    view.pick = Some(0);
    assert!(!view.card_input_active());
    view.pick = Some(1);
    assert_eq!(view.answer.query, "先补测试");
    // 终端处于独立 asking 态时同样激活卡片内输入框。
    view.screen.menu = None;
    view.screen.asking = Some(crate::cli::screen::Asking {
        context: String::new(),
        title: "用哪个？".into(),
        back: Back::Escape,
    });
    assert!(view.card_input_active());
}
