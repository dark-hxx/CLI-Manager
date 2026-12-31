use super::*;
use crate::style::Theme;

#[test]
fn parses_headings_lists_quotes_tables_code_math_and_autolinks() {
    let md = "\
# 一级标题

普通段落包含 **加粗**、*斜体*、~~删除~~、`cargo test`、以及 https://example.org/docs。

- 一级项目
  - 二级项目
    - 三级项目
1. 第一条
   1. 子项 a
- [x] 已完成任务
- [ ] 待办任务

> 引用内容
>
> 第二段引用

| 名称 | 状态 |
|:-----|-----:|
| `alpha` | ok |

```rust
fn demo() {}
```

行内公式 $x^2 + y^2$ 和独立公式：

$$
E = mc^2
$$
";
    let blocks = parse(md);
    assert!(matches!(blocks[0].kind, BlockKind::Heading(1)));
    assert_eq!(blocks[0].rich.display, "一级标题");

    let p1 = &blocks[1];
    assert!(matches!(p1.kind, BlockKind::Paragraph));
    assert_eq!(
        p1.rich.copy_slice(0..p1.rich.display.len()),
        "普通段落包含 加粗、斜体、删除、cargo test、以及 https://example.org/docs。"
    );
    assert_eq!(p1.rich.code_pills.len(), 1);
    assert_eq!(p1.rich.code_runs.len(), 1);
    assert_eq!(p1.rich.links.len(), 1);
    assert_eq!(
        p1.rich.links[0].target,
        LinkTarget::External("https://example.org/docs".to_owned())
    );

    // 列表标记与缩进层级
    assert!(matches!(blocks[2].marker, Some(ListMarker::Bullet(1))));
    assert_eq!(blocks[2].indent, 0);
    assert!(matches!(blocks[3].marker, Some(ListMarker::Bullet(2))));
    assert_eq!(blocks[3].indent, 1);
    assert!(matches!(blocks[4].marker, Some(ListMarker::Bullet(3))));
    assert_eq!(blocks[4].indent, 2);
    assert!(matches!(&blocks[5].marker, Some(ListMarker::Ordered(s)) if s == "1."));
    assert!(matches!(&blocks[6].marker, Some(ListMarker::Ordered(s)) if s == "a."));
    assert!(matches!(blocks[7].marker, Some(ListMarker::Task(true))));
    assert!(matches!(blocks[8].marker, Some(ListMarker::Task(false))));

    // 引用
    let quote_blocks: Vec<_> = blocks.iter().filter(|b| b.quote > 0).collect();
    assert_eq!(quote_blocks.len(), 2);

    // 表格
    let table_head = blocks
        .iter()
        .find(|b| matches!(b.kind, BlockKind::TableHead))
        .unwrap();
    assert_eq!(table_head.cells.len(), 2);
    assert_eq!(table_head.alignments, [Alignment::Left, Alignment::Right]);
    let table_row = blocks
        .iter()
        .find(|b| matches!(b.kind, BlockKind::TableRow))
        .unwrap();
    assert_eq!(
        table_row.cells[0].copy_slice(0..table_row.cells[0].display.len()),
        "alpha"
    );

    // 代码块
    let code_block = blocks
        .iter()
        .find(|b| matches!(b.kind, BlockKind::Code { .. }))
        .unwrap();
    assert!(matches!(
        &code_block.kind,
        BlockKind::Code { language, raw } if language == "rust" && raw.trim() == "fn demo() {}"
    ));

    // 公式
    let inline_math_block = blocks.iter().find(|b| !b.rich.formulas.is_empty()).unwrap();
    assert_eq!(inline_math_block.rich.formulas[0].source, "x^2 + y^2");
    assert!(
        blocks
            .iter()
            .any(|b| matches!(&b.kind, BlockKind::DisplayMath { source } if source.trim() == "E = mc^2"))
    );
}

#[test]
fn classifies_file_links_and_blocks_unsafe_schemes() {
    assert_eq!(
        classify_link("https://github.com/dark-hxx/CLI-Manager"),
        Some(LinkTarget::External(
            "https://github.com/dark-hxx/CLI-Manager".to_owned()
        ))
    );
    assert_eq!(
        classify_link("mailto:dev@example.org"),
        Some(LinkTarget::External("mailto:dev@example.org".to_owned()))
    );

    let win = classify_link("file:///f:/github/cli-m/CLI-Manager/src/conversation/view.rs#L10-L20")
        .unwrap();
    match win {
        LinkTarget::File {
            raw,
            icon_name,
            line,
            is_dir,
        } => {
            assert!(raw.ends_with("view.rs"), "{raw}");
            assert_eq!(icon_name, "view.rs");
            assert_eq!(line, Some(10));
            assert!(!is_dir);
        }
        other => panic!("expected file target, got {other:?}"),
    }

    let unix = classify_link("file:///tmp/demo/main.rs#L5").unwrap();
    match unix {
        LinkTarget::File {
            raw,
            icon_name,
            line,
            is_dir,
        } => {
            assert!(raw.ends_with("main.rs"), "{raw}");
            assert_eq!(icon_name, "main.rs");
            assert_eq!(line, Some(5));
            assert!(!is_dir);
        }
        other => panic!("expected file target, got {other:?}"),
    }

    assert_eq!(
        classify_link("src/main.rs:42"),
        Some(LinkTarget::File {
            raw: "src/main.rs".to_owned(),
            icon_name: "main.rs".to_owned(),
            line: Some(42),
            is_dir: false,
        })
    );

    // vscode / cursor 协议与目录结尾
    let vsc = classify_link("vscode://file/f:/repo/src/ui.rs:18:2").unwrap();
    assert_eq!(
        vsc,
        LinkTarget::File {
            raw: "f:/repo/src/ui.rs".to_owned(),
            icon_name: "ui.rs".to_owned(),
            line: Some(18),
            is_dir: false,
        }
    );
    let cur_dir = classify_link("cursor://file/tmp/repo/src-tauri/resources/").unwrap();
    assert_eq!(
        cur_dir,
        LinkTarget::File {
            raw: "/tmp/repo/src-tauri/resources/".to_owned(),
            icon_name: "resources".to_owned(),
            line: None,
            is_dir: true,
        }
    );

    for blocked in [
        "",
        "#section",
        "?query=1",
        "javascript:alert(1)",
        "data:text/html,hi",
        "//evil-server/share/a.txt",
        r"\\evil-server\share\a.txt",
        "file://evil-server/share/a.txt",
        "https://example.org/a\nb",
    ] {
        assert_eq!(classify_link(blocked), None, "should reject {blocked}");
    }
}

#[test]
fn file_links_with_backticks_omit_code_pill_and_strip_icon_padding_on_copy() {
    let md = "改动了 [`view.rs`](file:///f:/repo/src/view.rs#L8) 与 `cargo test`。";
    let blocks = parse(md);
    assert_eq!(blocks.len(), 1);
    let rich = &blocks[0].rich;
    // 只有 `cargo test` 有灰底胶囊；文件链接内的反引号不套灰底胶囊。
    assert_eq!(rich.code_pills.len(), 1);
    assert_eq!(rich.code_runs.len(), 1);
    assert_eq!(rich.links.len(), 1);
    assert!(rich.links[0].icon_prefix.is_some());

    // 完整复制不含 NBSP 填充与图标占位。
    assert_eq!(
        rich.copy_slice(0..rich.display.len()),
        "改动了 view.rs 与 cargo test。"
    );

    // 部分划选（穿过文件图标占位与代码胶囊半截）同样不会露出 NBSP。
    let link_end = rich.links[0].range.end;
    let partial = rich.copy_slice(0..link_end);
    assert_eq!(partial, "改动了 view.rs");
    assert!(!partial.contains('\u{00A0}'));

    let pill = &rich.code_pills[0];
    let mid = rich.copy_slice(pill.start..pill.start + 5);
    assert!(!mid.contains('\u{00A0}'));
    assert!(mid.starts_with('c'));
}

#[test]
fn build_highlights_are_sorted_disjoint_and_aligned_with_code_runs() {
    let md = "前文 **粗体 `mid_code` 尾部** 和 [`file.rs`](src/file.rs) 以及 **`bold_code`**。";
    let blocks = parse(md);
    let rich = &blocks[0].rich;
    for light in [true, false] {
        let theme = Theme::new(light);
        let spans = rich.build_highlights(false, theme);
        let mut prev_end = 0usize;
        for (r, _) in &spans {
            assert!(r.start < r.end);
            assert!(r.start >= prev_end);
            assert!(rich.display.is_char_boundary(r.start));
            assert!(rich.display.is_char_boundary(r.end));
            prev_end = r.end;
        }
        // 每个 code_run 必须被某条/某组 highlight 精确覆盖，不能跨越一半。
        for cr in &rich.code_runs {
            assert!(spans.iter().any(|(r, _)| r.start == cr.start));
            assert!(spans.iter().any(|(r, _)| r.end == cr.end));
            for (r, _) in &spans {
                let disjoint = r.end <= cr.start || r.start >= cr.end;
                let inside = cr.start <= r.start && r.end <= cr.end;
                assert!(disjoint || inside, "span {r:?} crosses code_run {cr:?}");
            }
        }
    }
}

#[test]
fn parses_all_gfm_callout_kinds_with_nested_blocks() {
    let md = "\
> [!NOTE]
> 这是说明，含 `inline` 与 **加粗**。
>
> - 子列表

> [!TIP]
> 建议提示

> [!IMPORTANT]
> 重要提醒

> [!WARNING]
> 警告信息

> [!CAUTION]
> 高危操作
";
    let blocks = parse(md);
    assert_eq!(blocks.len(), 5);
    let kinds: Vec<CalloutKind> = blocks
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Callout { kind, .. } => *kind,
            other => panic!("expected Callout, got {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            CalloutKind::Note,
            CalloutKind::Tip,
            CalloutKind::Important,
            CalloutKind::Warning,
            CalloutKind::Caution,
        ]
    );
    let BlockKind::Callout { body, .. } = &blocks[0].kind else {
        unreachable!();
    };
    assert_eq!(body.len(), 2);
    assert!(matches!(body[1].marker, Some(ListMarker::Bullet(1))));
}

#[test]
fn parses_safe_whitelist_html_and_keeps_unsafe_html_literal() {
    let md = "\
第一行<br>第二行<br />使用 <kbd>Ctrl</kbd>+<kbd>C</kbd>，公式 x<sup>2</sup> + H<sub>2</sub>O + y<sub>max</sub> 与角标<sup>[1]</sup><sub>tag</sub>。

| 列A | 列B |
|:----|:----|
| 第一行非常长<br/>第二行短 | ok |

<details>
<summary>点击查看 **空行版**</summary>

- 列表项 1
- `src/ui.rs`

</details>

<details open>
<summary>紧凑版 **默认展开**</summary>
直接跟在下面的 **正文** 和 `code`
</details>

<script>alert(1)</script> <img src=x onerror=alert(2)>
";
    let blocks = parse(md);

    // 段落里的 <br>、<kbd>、Unicode 上下标 + 回退 Script
    let p = &blocks[0];
    assert!(p.rich.display.contains("第一行\n第二行\n使用 "));
    assert_eq!(p.rich.kbd_pills.len(), 2);
    assert!(p.rich.display.contains("x²"));
    assert!(p.rich.display.contains("H₂O"));
    assert!(p.rich.display.contains("yₘₐₓ"));
    assert_eq!(p.rich.scripts.len(), 2);
    assert_eq!(
        p.rich.copy_slice(0..p.rich.display.len()),
        "第一行\n第二行\n使用 Ctrl+C，公式 x² + H₂O + yₘₐₓ 与角标[1]tag。"
    );

    // 表格单元格 <br/> 换行按最长单行计宽
    let th_row = blocks
        .iter()
        .find(|b| matches!(b.kind, BlockKind::TableRow))
        .unwrap();
    assert!(th_row.cells[0].display.contains('\n'));
    let widths = table_widths(std::slice::from_ref(th_row), 1.0);
    let single_line_widths = table_widths(
        &[{
            let mut copy = th_row.clone();
            let mut r = RichText::default();
            r.push("第一行非常长xxxxxxxxxx", SpanStyle::default());
            copy.cells[0] = r;
            copy
        }],
        1.0,
    );
    assert!(widths[0] <= single_line_widths[0]);
    let larger_widths = table_widths(std::slice::from_ref(th_row), 18. / 13.);
    let smaller_widths = table_widths(std::slice::from_ref(th_row), 11. / 13.);
    assert!(larger_widths[0] > widths[0]);
    assert!(smaller_widths[0] <= widths[0]);

    // 空行分隔的 <details>
    let details_blocks: Vec<_> = blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Details {
                summary,
                default_open,
                body,
            } => Some((summary, *default_open, body)),
            _ => None,
        })
        .collect();
    assert_eq!(details_blocks.len(), 2);
    assert_eq!(
        details_blocks[0].0.copy_slice(0..details_blocks[0].0.display.len()),
        "点击查看 空行版"
    );
    assert!(!details_blocks[0].1);
    assert_eq!(details_blocks[0].2.len(), 2);

    // 紧凑且默认展开的 <details open>
    assert_eq!(
        details_blocks[1].0.copy_slice(0..details_blocks[1].0.display.len()),
        "紧凑版 默认展开"
    );
    assert!(details_blocks[1].1);
    assert!(!details_blocks[1].2.is_empty());

    // 未关闭的流式 <details> 不丢正文
    let streaming = parse("<details>\n<summary>流式</summary>\n\n正在输出...");
    assert!(matches!(streaming[0].kind, BlockKind::Details { .. }));

    // 非白名单 HTML 保持纯文本字面量
    let unsafe_block = blocks.last().unwrap();
    assert!(unsafe_block.rich.display.contains("<script>alert(1)</script>"));
    assert!(unsafe_block.rich.links.is_empty());
}

#[test]
fn diff_code_block_classifies_added_removed_hunk_and_headers() {
    let diff = "\
diff --git a/src/ui.rs b/src/ui.rs
index 1111111..2222222 100644
--- a/src/ui.rs
+++ b/src/ui.rs
@@ -10,3 +10,3 @@
 unchanged
-old_call();
+new_call();";
    let theme = Theme::new(true);
    let (marks, tints) = diff_highlights_and_tints(diff, theme);
    assert_eq!(tints.len(), 8);
    assert!(tints[0].is_some()); // diff --git
    assert!(tints[1].is_none()); // index
    assert!(tints[2].is_some()); // ---
    assert!(tints[3].is_some()); // +++
    assert!(tints[4].is_some()); // @@
    assert!(tints[5].is_none()); // context
    assert!(tints[6].as_ref().unwrap().1.is_some()); // - line has accent bar
    assert!(tints[7].as_ref().unwrap().1.is_some()); // + line has accent bar
    assert!(!marks.is_empty());
}

#[test]
fn promotes_file_citations_with_short_names_dir_icons_and_collision_disambiguation() {
    let idx = FileIndex::from_entries(
        std::path::PathBuf::from(r"F:\repo"),
        &[
            ("Cargo.toml", false),
            ("src/ui.rs", false),
            ("src/conversation/markdown.rs", false),
            ("src/files/markdown.rs", false),
            ("src-tauri/resources", true),
            ("apps/web/dist", true),
        ],
    );
    let md = "\
改动了 `src/ui.rs:42`、`Cargo.toml`、`src-tauri/resources`、目录 apps/web/dist，\
版本 `v1.5.1` 与 [自定义链接](Cargo.toml)；\
同名文件：`src/conversation/markdown.rs` 与 `src/files/markdown.rs`。";

    let raw_blocks = parse(md);
    let resolved = resolve_blocks_for_index(&raw_blocks, Some(&idx));
    let rich = &resolved[0].rich;

    // `v1.5.1` 保留为行内代码胶囊；promoted 项不留代码胶囊
    assert_eq!(rich.code_pills.len(), 1);
    assert_eq!(
        rich.copy_slice(rich.code_pills[0].clone()),
        "v1.5.1"
    );

    let full_copy = rich.copy_slice(0..rich.display.len());
    assert!(!full_copy.contains('\u{00A0}'));
    assert!(full_copy.contains("ui.rs:42"), "{full_copy}");
    assert!(full_copy.contains("Cargo.toml"), "{full_copy}");
    assert!(full_copy.contains("src-tauri/resources"), "{full_copy}");
    assert!(full_copy.contains("apps/web/dist"), "{full_copy}");
    assert!(full_copy.contains("自定义链接"), "{full_copy}");
    assert!(full_copy.contains("conversation/markdown.rs"), "{full_copy}");
    assert!(full_copy.contains("files/markdown.rs"), "{full_copy}");

    // 检查目录图标与文件图标标记
    assert!(rich.links.iter().any(|l| matches!(
        &l.target,
        LinkTarget::File { icon_name, is_dir: true, .. } if icon_name == "resources"
    )));
    assert!(rich.links.iter().any(|l| matches!(
        &l.target,
        LinkTarget::File { icon_name, is_dir: true, .. } if icon_name == "dist"
    )));
    // 无同名冲突：短文件名 ui.rs:42
    let ui_link = rich
        .links
        .iter()
        .find(|l| matches!(&l.target, LinkTarget::File { line: Some(42), .. }))
        .unwrap();
    assert_eq!(rich.copy_slice(ui_link.range.clone()), "ui.rs:42");
    // [自定义链接](Cargo.toml) 不被改写成文件名
    assert!(rich.links.iter().any(|l| rich.copy_slice(l.range.clone()) == "自定义链接"));
}

#[test]
fn selection_extraction_keeps_flat_ix_consistent_across_callout_details_and_mermaid() {
    let md = "\
> [!NOTE]
> 提示内部第一段

<details>
<summary>隐藏块</summary>

不应被抽取的隐藏正文

</details>

```mermaid
flowchart TD
  A[开始] --> B[结束]
```

结尾段落";
    let blocks = parse(md);
    let mut view = super::super::View::new();
    let item_id = 7u64;
    let row_ix = 0usize;
    let resolved = view.resolved_blocks(item_id, &blocks);

    // 校验 flat_ix 稳定先序计数：
    // 0: Callout, 1: Callout body[0]
    // 2: Details (summary at block 2, body at 3 [skipped when collapsed])
    // 4: Mermaid Code block
    // 5: 结尾段落
    let sel = ChatSelection {
        anchor: super::super::selection::ChatPoint {
            seg: SegId::new(row_ix, item_id, 0, 0, 0),
            offset: 0,
        },
        anchor_end: None,
        head: super::super::selection::ChatPoint {
            seg: SegId::new(row_ix, item_id, 5, 0, 0),
            offset: 100,
        },
        press_pos: gpui::point(gpui::px(0.), gpui::px(0.)),
        dragging: false,
        active: true,
        mode: super::super::selection::SelectMode::Char,
        pending_link: None,
    };

    let mut out = Vec::new();
    extract_blocks_selection(&view, row_ix, item_id, &resolved, &sel, &mut out);
    assert_eq!(
        out,
        vec![
            "提示内部第一段",
            "隐藏块",
            "```mermaid\nflowchart TD\n  A[开始] --> B[结束]\n```",
            "结尾段落",
        ]
    );

    // 展开 <details> 后，hidden body (block_ix = 3) 被抽取，下游 Mermaid (4) 与结尾段落 (5) 编号保持不变
    view.folds
        .insert((Fold::Details, block_fold_key(item_id, 2)), true);
    let sel_open = ChatSelection {
        anchor: super::super::selection::ChatPoint {
            seg: SegId::new(row_ix, item_id, 0, 0, 0),
            offset: 0,
        },
        anchor_end: None,
        head: super::super::selection::ChatPoint {
            seg: SegId::new(row_ix, item_id, 5, 0, 0),
            offset: 100,
        },
        press_pos: gpui::point(gpui::px(0.), gpui::px(0.)),
        dragging: false,
        active: true,
        mode: super::super::selection::SelectMode::Char,
        pending_link: None,
    };
    let mut out_open = Vec::new();
    extract_blocks_selection(&view, row_ix, item_id, &resolved, &sel_open, &mut out_open);
    assert_eq!(
        out_open,
        vec![
            "提示内部第一段",
            "隐藏块",
            "不应被抽取的隐藏正文",
            "```mermaid\nflowchart TD\n  A[开始] --> B[结束]\n```",
            "结尾段落",
        ]
    );
}

#[test]
fn br_splits_flow_pieces_when_mixed_with_scripts_and_preserves_copy_newline() {
    let md = "前文<sup>[1]</sup><sub>tag</sub>。<br/>第二行结尾";
    let blocks = parse(md);
    assert_eq!(blocks.len(), 1);
    let rich = &blocks[0].rich;
    assert!(rich.has_flow_widgets());
    let pieces = rich.pieces();
    assert!(pieces.iter().any(|p| matches!(p, RichPiece::Break)));

    let view = super::super::View::new();
    let item_id = 11u64;
    let row_ix = 0usize;
    let resolved = view.resolved_blocks(item_id, &blocks);
    let sel = ChatSelection {
        anchor: super::super::selection::ChatPoint {
            seg: SegId::new(row_ix, item_id, 0, 0, 0),
            offset: 0,
        },
        anchor_end: None,
        head: super::super::selection::ChatPoint {
            seg: SegId::new(row_ix, item_id, 0, 0, pieces.len()),
            offset: 100,
        },
        press_pos: gpui::point(gpui::px(0.), gpui::px(0.)),
        dragging: false,
        active: true,
        mode: super::super::selection::SelectMode::Char,
        pending_link: None,
    };
    let mut out = Vec::new();
    extract_blocks_selection(&view, row_ix, item_id, &resolved, &sel, &mut out);
    assert_eq!(out, vec!["前文[1]tag。\n第二行结尾"]);
}
