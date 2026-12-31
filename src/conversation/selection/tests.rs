use super::*;
use crate::{
    cli::{
        log::{Body, Item, Progress, Told},
        picture::Picture,
    },
    conversation::{feed::Snapshot, timeline},
    settings::ProcessDensity,
};
use gpui::{Bounds, Pixels, point, px, size};
use std::sync::Arc;

#[test]
fn seg_id_ordering_matches_reading_order() {
    let a = SegId::new(0, 1, 0, 0, 0);
    let b = SegId::new(0, 1, 1, 0, 0);
    let c = SegId::new(0, 1, 1, 1, 0);
    let d = SegId::new(0, 1, 1, 1, 1);
    let e = SegId::new(0, 2, 0, 0, 0);
    let f = SegId::new(1, 3, 0, 0, 0);
    assert!(a < b && b < c && c < d && d < e && e < f);
}

#[test]
fn chat_selection_handles_forward_backward_word_and_inactive_ranges() {
    let s1 = SegId::new(0, 1, 0, 0, 0);
    let s2 = SegId::new(0, 1, 1, 0, 0);
    let s3 = SegId::new(1, 2, 0, 0, 0);

    // 未激活时不返回任何选区。
    let inactive = ChatSelection {
        anchor: ChatPoint { seg: s1, offset: 2 },
        anchor_end: None,
        head: ChatPoint { seg: s1, offset: 5 },
        press_pos: point(px(0.), px(0.)),
        dragging: false,
        active: false,
        mode: SelectMode::Char,
        pending_link: None,
    };
    assert!(!inactive.is_active());
    assert_eq!(inactive.range_for(s1, 10), None);

    // 反向跨段划选：head < anchor。
    let reverse = ChatSelection {
        anchor: ChatPoint { seg: s3, offset: 4 },
        anchor_end: None,
        head: ChatPoint { seg: s1, offset: 3 },
        press_pos: point(px(0.), px(0.)),
        dragging: false,
        active: true,
        mode: SelectMode::Char,
        pending_link: None,
    };
    assert_eq!(reverse.range_for(s1, 10), Some(3..10));
    assert_eq!(reverse.range_for(s2, 8), Some(0..8));
    assert_eq!(reverse.range_for(s3, 9), Some(0..4));

    // 双击单词往回拖：仍保留最初选中的词尾。
    let word_back = ChatSelection {
        anchor: ChatPoint { seg: s2, offset: 4 },
        anchor_end: Some(9),
        head: ChatPoint { seg: s1, offset: 2 },
        press_pos: point(px(0.), px(0.)),
        dragging: true,
        active: true,
        mode: SelectMode::Word,
        pending_link: None,
    };
    assert_eq!(word_back.range_for(s1, 10), Some(2..10));
    assert_eq!(word_back.range_for(s2, 12), Some(0..9));

    // 在原始单词内部拖动：保持整词选中。
    let word_inside = ChatSelection {
        head: ChatPoint { seg: s2, offset: 6 },
        ..word_back
    };
    assert_eq!(word_inside.range_for(s2, 12), Some(4..9));
}

#[test]
fn word_range_selects_identifiers_cjk_and_end_boundary() {
    let sample = "hello_world 中文词";
    assert_eq!(&sample[word_range(sample, 3)], "hello_world");
    assert_eq!(&sample[word_range(sample, 11)], " ");
    let zh_start = sample.find("中文").unwrap();
    assert!(!sample[word_range(sample, zh_start)].is_empty());
    assert!(!sample[word_range(sample, sample.len())].is_empty());
    assert_eq!(word_range("", 0), 0..0);
}

#[test]
fn extract_selected_text_spans_prompt_reply_tables_code_and_thought() {
    let mut items = Vec::new();
    let mut push_item = |id: u64, body: Body| {
        items.push(Arc::new(Item { id, at: None, body }));
    };

    push_item(
        0,
        Body::Prompt {
            text: "请检查代码".to_owned(),
            pictures: Vec::<Picture>::new(),
            inserted: false,
        },
    );
    push_item(
        1,
        Body::Thought {
            text: "先查看模块结构".to_owned(),
            ms: Some(1200),
        },
    );
    let reply_md = "\
已经更新 [`view.rs`](file:///f:/repo/src/view.rs#L12) 与 `cargo test`。

| 列A | 列B |
|---|---|
| 甲 | 乙 |

```rust
let ok = true;
```";
    push_item(
        2,
        Body::Reply {
            text: reply_md.to_owned(),
            blocks: markdown::parse(reply_md).into(),
            last: true,
            by: None,
        },
    );

    let rows = timeline::rows(&items);
    let rounds = timeline::rounds(&items, &rows);
    let snapshot = Snapshot {
        items: items.into(),
        rows: rows.into(),
        rounds: rounds.into(),
        tasks: Arc::from([]),
        progress: Progress::Idle,
        active: None,
        set: Told::default(),
        model: None,
        effort: None,
        usage: None,
        speed: None,
        last_turn_ms: None,
        sent: 1,
        limited: false,
        more: false,
    };

    let mut view = View::new();
    view.snapshot = Some(snapshot);

    // 默认标准模式下，已折叠的 Turn 不展开 Thought。选区从 Prompt 到代码块末尾：
    // 即使 VisibleRegistry 为空（模拟虚拟滚动移出可视区），仍能完整抽取。
    let last_row = 1usize;
    let reply_blocks_len = match &view.snapshot.as_ref().unwrap().items[2].body {
        Body::Reply { blocks, .. } => blocks.len(),
        _ => unreachable!(),
    };
    view.selection = Some(ChatSelection {
        anchor: ChatPoint {
            seg: SegId::new(0, 0, 0, 0, 0),
            offset: "请".len(),
        },
        anchor_end: None,
        head: ChatPoint {
            seg: SegId::new(last_row, 2, reply_blocks_len - 1, 0, 0),
            offset: "let ok = true;".len(),
        },
        press_pos: point(px(0.), px(0.)),
        dragging: false,
        active: true,
        mode: SelectMode::Char,
        pending_link: None,
    });

    let extracted = extract_selected_text(&view, "图片", ProcessDensity::Standard).unwrap();
    assert_eq!(
        extracted,
        "检查代码\n已经更新 view.rs 与 cargo test。\n列A\t列B\n甲\t乙\nlet ok = true;"
    );
    assert!(!extracted.contains('\u{00A0}'));

    // 若展开了 Turn（Detailed 模式），则也包含中间展开的 Thought。
    let detailed = extract_selected_text(&view, "图片", ProcessDensity::Detailed).unwrap();
    assert_eq!(
        detailed,
        "检查代码\n先查看模块结构\n已经更新 view.rs 与 cargo test。\n列A\t列B\n甲\t乙\nlet ok = true;"
    );
}

#[test]
fn horizontal_distance_measures_gap_outside_bounds() {
    let b: Bounds<Pixels> = Bounds::new(point(px(100.), px(20.)), size(px(80.), px(20.)));
    assert_eq!(horizontal_distance(b, px(50.)), px(50.));
    assert_eq!(horizontal_distance(b, px(120.)), px(0.));
    assert_eq!(horizontal_distance(b, px(210.)), px(30.));
}

#[test]
fn extract_selected_text_keeps_inserted_prompts_and_per_segment_folding() {
    let mut items = Vec::new();
    let mut push_item = |id: u64, body: Body| {
        items.push(Arc::new(Item { id, at: None, body }));
    };

    push_item(
        0,
        Body::Prompt {
            text: "原提问".to_owned(),
            pictures: Vec::<Picture>::new(),
            inserted: false,
        },
    );
    push_item(
        1,
        Body::Thought {
            text: "前段思考".to_owned(),
            ms: Some(1200),
        },
    );
    push_item(
        2,
        Body::Prompt {
            text: "中途插话".to_owned(),
            pictures: Vec::<Picture>::new(),
            inserted: true,
        },
    );
    push_item(
        3,
        Body::Thought {
            text: "后段思考".to_owned(),
            ms: Some(1200),
        },
    );
    let reply_md = "最终答复";
    push_item(
        4,
        Body::Reply {
            text: reply_md.to_owned(),
            blocks: markdown::parse(reply_md).into(),
            last: true,
            by: None,
        },
    );

    let rows = timeline::rows(&items);
    let rounds = timeline::rounds(&items, &rows);
    let reply_key = rows[1].key;
    let snapshot = Snapshot {
        items: items.into(),
        rows: rows.into(),
        rounds: rounds.into(),
        tasks: Arc::from([]),
        progress: Progress::Idle,
        active: None,
        set: Told::default(),
        model: None,
        effort: None,
        usage: None,
        speed: None,
        last_turn_ms: None,
        sent: 2,
        limited: false,
        more: false,
    };

    let mut view = View::new();
    view.snapshot = Some(snapshot);
    // 预先打开两条思考自身的折叠，确保下面测试直接反映前后两段 Fold::Turn 的独立收放。
    view.folds.insert((Fold::Thought, 1), true);
    view.folds.insert((Fold::Thought, 3), true);
    view.selection = Some(ChatSelection {
        anchor: ChatPoint {
            seg: SegId::new(0, 0, 0, 0, 0),
            offset: 0,
        },
        anchor_end: None,
        head: ChatPoint {
            seg: SegId::new(1, 4, 0, 0, 0),
            offset: reply_md.len(),
        },
        press_pos: point(px(0.), px(0.)),
        dragging: false,
        active: true,
        mode: SelectMode::Char,
        pending_link: None,
    });

    // 默认折叠时，前后过程收起，但插话气泡仍可见且参与复制。
    let standard = extract_selected_text(&view, "图片", ProcessDensity::Standard).unwrap();
    assert_eq!(standard, "原提问\n中途插话\n最终答复");

    // 单独展开前段（seg_key = items[1].id = 1），仅纳入前段思考。
    view.folds.insert((Fold::Turn, 1), true);
    let first_open = extract_selected_text(&view, "图片", ProcessDensity::Standard).unwrap();
    assert_eq!(first_open, "原提问\n前段思考\n中途插话\n最终答复");

    // 改展末段（seg_key = reply_key = 4），仅纳入后段思考。
    view.folds.remove(&(Fold::Turn, 1));
    view.folds.insert((Fold::Turn, reply_key), true);
    let second_open = extract_selected_text(&view, "图片", ProcessDensity::Standard).unwrap();
    assert_eq!(second_open, "原提问\n中途插话\n后段思考\n最终答复");
}
