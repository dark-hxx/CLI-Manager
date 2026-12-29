use super::*;

fn document(body: &str) -> Document {
    parse(body, Theme::new(false))
}

fn valid_spans(text: &str, marks: &[(std::ops::Range<usize>, HighlightStyle)]) {
    let mut previous_end = 0;
    for (range, _) in marks {
        assert!(range.start >= previous_end && range.start < range.end);
        assert!(range.end <= text.len());
        assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
        previous_end = range.end;
    }
}

#[test]
fn headings_paragraphs_quotes_rules_and_breaks_keep_order() {
    let doc = document(
        "# 一\n\n## 二\n\n### 三\n\n#### 四\n\n##### 五\n\n###### 六\n\n普通\n段落  \n硬换行\n\n> 引用\n>\n> 第二段\n\n---\n\n尾部",
    );
    assert!(!doc.limited);
    for (index, block) in doc.blocks[..6].iter().enumerate() {
        assert_eq!(block.kind, Some(Kind::Heading(index as u8 + 1)));
    }
    assert_eq!(doc.blocks[6].text, "普通 段落\n硬换行");
    assert_eq!(doc.blocks[7].quote, 1);
    assert_eq!(doc.blocks[8].quote, 1);
    assert_eq!(doc.blocks[9].kind, Some(Kind::Rule));
    assert_eq!(doc.blocks[10].text, "尾部");
    assert_eq!(doc.blocks[10].quote, 0);
}

#[test]
fn tight_nested_and_ordered_lists_do_not_drop_text_or_numbering() {
    let doc = document("3. 第一项\n   - 嵌套甲\n   - 嵌套乙\n4. 第二项\n\n后续");
    let texts: Vec<_> = doc.blocks.iter().map(|b| b.text.as_str()).collect();
    assert_eq!(texts, ["第一项", "嵌套甲", "嵌套乙", "第二项", "后续"]);
    let markers: Vec<_> = doc.blocks.iter().map(|b| b.marker.as_deref()).collect();
    assert_eq!(
        markers,
        [Some("3."), Some("•"), Some("•"), Some("4."), None]
    );
    assert_eq!(
        doc.blocks.iter().map(|b| b.indent).collect::<Vec<_>>(),
        [0, 1, 1, 0, 0]
    );
}

#[test]
fn nested_quotes_restore_depth_across_paragraphs_lists_and_code() {
    let doc = document(
        "> 外层\n>\n> > 内层\n> >\n> > - 列表\n> >\n> > ```text\n> > 源码\n> > ```\n>\n> 回到外层\n\n结束",
    );
    assert_eq!(
        doc.blocks.iter().map(|b| b.quote).collect::<Vec<_>>(),
        [1, 2, 2, 2, 1, 0]
    );
    assert_eq!(doc.blocks[2].marker.as_deref(), Some("•"));
    assert_eq!(doc.blocks[3].kind, Some(Kind::Code));
    assert_eq!(doc.blocks[3].text, "源码\n");
}

#[test]
fn nested_list_markers_follow_master_css_and_restore_parent_counters() {
    // A list starting at 4 cannot interrupt a paragraph in CommonMark;
    // the blank line and six-space content indent open the third level.
    let doc = document(
        "- 外层\n  - 二层\n    - 三层\n  - 二层续\n- 外层续\n\n3. 数字\n   1. 字母\n\n      4. 罗马\n\n   2. 字母续\n4. 数字续",
    );
    let markers: Vec<_> = doc
        .blocks
        .iter()
        .map(|b| b.marker.as_deref().unwrap())
        .collect();
    assert_eq!(
        markers,
        ["•", "◦", "▪", "◦", "•", "3.", "a.", "iv.", "b.", "4."]
    );
    assert_eq!(ordered_marker(26, 2), "z.");
    assert_eq!(ordered_marker(27, 2), "aa.");
    assert_eq!(ordered_marker(3999, 3), "mmmcmxcix.");
    assert_eq!(ordered_marker(4000, 3), "4000.");
    assert_eq!(ordered_marker(0, 2), "0.");
}

#[test]
fn loose_lists_and_read_only_tasks_have_one_marker() {
    let doc = document("- 第一段\n\n  第二段\n\n- [x] 已完成\n\n- [ ] 待办");
    assert_eq!(doc.blocks[0].marker.as_deref(), Some("•"));
    assert_eq!(doc.blocks[1].text, "第二段");
    assert!(doc.blocks[1].marker.is_none());
    assert_eq!(doc.blocks[2].marker.as_deref(), Some("☑"));
    assert_eq!(doc.blocks[3].marker.as_deref(), Some("☐"));
    assert_eq!(doc.blocks[2].text, "已完成");
}

#[test]
fn nested_inline_styles_restore_parent_style_and_use_utf8_spans() {
    let doc = document(
        "**粗体 *斜体 `代码`* 还粗** ~~删除~~ [链接](https://example.test) <https://example.test>",
    );
    let block = &doc.blocks[0];
    assert_eq!(
        block.text,
        "粗体 斜体 代码 还粗 删除 链接 https://example.test"
    );
    valid_spans(&block.text, &block.marks);
    let style_for = |word: &str| {
        let at = block.text.find(word).unwrap();
        block
            .marks
            .iter()
            .find(|(range, _)| range.contains(&at))
            .unwrap()
            .1
    };
    let code = style_for("代码");
    assert_eq!(code.font_weight, Some(FontWeight::BOLD));
    assert_eq!(code.font_style, Some(FontStyle::Italic));
    assert!(code.background_color.is_some());
    assert_eq!(style_for("还粗").font_style, None);
    assert_eq!(style_for("还粗").font_weight, Some(FontWeight::BOLD));
    assert!(style_for("删除").strikethrough.is_some());
    assert!(style_for("链接").color.is_some());
    let heading = document("# [标题链接](https://example.test/head)");
    assert_eq!(heading.blocks[0].links[0].1, "https://example.test/head");
    assert_eq!(heading.blocks[0].links[0].0, 0.."标题链接".len());
    assert_eq!(block.links.len(), 2);
    assert_eq!(
        block.links[0].0,
        block.text.find("链接").unwrap()..block.text.find("链接").unwrap() + "链接".len()
    );
    assert_eq!(block.links[0].1, "https://example.test");
    assert_eq!(block.links[1].1, "https://example.test");
    assert!(allowed_destination("https://example.test/path?q=1").is_some());
    assert!(allowed_destination("mailto:user@example.test").is_some());
    let safe = safe_links(vec![
        (0..3, "https://example.test".into()),
        (4..8, "mailto:x@example.test".into()),
        (9..12, "javascript:alert(1)".into()),
        (13..17, "file:///private/x".into()),
    ]);
    assert_eq!(safe.len(), 2);
    for unsafe_url in [
        "javascript:alert(1)",
        "file:///private/data",
        "data:text/plain,x",
        "//example.test/path",
        "https://example.test/\n@evil.test",
    ] {
        assert!(allowed_destination(unsafe_url).is_none(), "{unsafe_url:?}");
    }
}

#[test]
fn tables_keep_cells_alignment_inline_styles_and_shared_scaled_widths() {
    let doc = document(
        "| 左 | 中 | 右 |\n| :--- | :---: | ---: |\n| 中文宽字符内容 | **粗体** | `值` |\n| a\\|b | | 42 |\n\n尾部",
    );
    assert_eq!(doc.blocks.len(), 4);
    assert_eq!(doc.blocks[0].kind, Some(Kind::TableHead));
    assert_eq!(doc.blocks[1].kind, Some(Kind::TableRow));
    for block in &doc.blocks[..3] {
        assert_eq!(block.cells.len(), 3);
        assert_eq!(
            block.alignments,
            [Alignment::Left, Alignment::Center, Alignment::Right]
        );
        for cell in &block.cells {
            valid_spans(&cell.text, &cell.marks);
        }
    }
    assert_eq!(doc.blocks[2].cells[0].text, "a|b");
    let linked = document("| 标题 |\n| --- |\n| [站点](https://example.test) |");
    assert_eq!(linked.blocks[0].cells[0].text, "标题");
    assert_eq!(linked.blocks[1].cells[0].text, "站点");
    assert_eq!(linked.blocks[1].cells[0].links[0].1, "https://example.test");
    assert_eq!(linked.blocks[1].cells[0].links[0].0, 0.."站点".len());
    assert!(doc.blocks[1].cells[1].marks[0].1.font_weight.is_some());
    assert!(doc.blocks[1].cells[2].marks[0].1.background_color.is_some());
    let normal = table_widths(&doc.blocks[..3], 14.);
    let large = table_widths(&doc.blocks[..3], 28.);
    assert!(normal[0] > normal[1]);
    assert!(large[0] > normal[0]);
    assert_eq!(doc.blocks[3].text, "尾部");
}

#[test]
fn table_links_use_cell_local_utf8_ranges_in_every_column() {
    let doc = document(
        "| 首列 | [头链接](https://example.test/head) | 末列 |\n| --- | --- | --- |\n| 一段较长的中文 | 前[甲](https://example.test/a)中[乙乙](https://example.test/b)后 | [短](https://example.test/c) 尾 |",
    );
    let header = &doc.blocks[0].cells[1];
    assert_eq!(header.links[0].0, 0.."头链接".len());
    let cells = &doc.blocks[1].cells;
    assert!(cells[0].links.is_empty());
    assert_eq!(cells[1].links.len(), 2);
    assert_eq!(&cells[1].text[cells[1].links[0].0.clone()], "甲");
    assert_eq!(&cells[1].text[cells[1].links[1].0.clone()], "乙乙");
    assert_eq!(cells[2].links[0].0, 0.."短".len());
    assert_eq!(cells[2].links[0].1, "https://example.test/c");
    for cell in cells {
        valid_spans(&cell.text, &cell.marks);
        for (range, _) in &cell.links {
            assert!(range.start < range.end && range.end <= cell.text.len());
            assert!(cell.text.is_char_boundary(range.start));
            assert!(cell.text.is_char_boundary(range.end));
        }
    }
}

#[test]
fn adjacent_tables_have_separate_headers_and_width_groups() {
    let doc = document("| A |\n| --- |\n| 甲 |\n\n| B | C |\n| --- | --- |\n| 乙 | 丙 |");
    assert_eq!(doc.blocks.len(), 4);
    assert_eq!(doc.blocks[0].kind, Some(Kind::TableHead));
    assert_eq!(doc.blocks[2].kind, Some(Kind::TableHead));
    assert_eq!(table_widths(&doc.blocks[..2], 14.).len(), 1);
    assert_eq!(table_widths(&doc.blocks[2..], 14.).len(), 2);
}

#[test]
fn registered_master_language_names_have_safe_lightweight_highlights() {
    for (language, sample) in [
        ("rust", "fn main() { let 名称 = 42; }"),
        ("rs", "fn main() {}"),
        ("javascript", "const value = 42;"),
        ("js", "const value = 42;"),
        ("jsx", "const view = <div />;"),
        ("typescript", "const value: number = 42;"),
        ("ts", "const value: number = 42;"),
        ("tsx", "const view = <div />;"),
        ("bash", "# comment\nprintf 'ok'"),
        ("sh", "# comment\nprintf 'ok'"),
        ("shell", "# comment\nprintf 'ok'"),
        ("powershell", "# comment\nWrite-Host 'ok'"),
        ("ps1", "# comment\nWrite-Host 'ok'"),
        ("css", "body { color: red; }"),
        ("json", "{\"key\": true}"),
        ("jsonl", "{\"key\": true}"),
        ("markdown", "<!-- comment -->"),
        ("md", "<!-- comment -->"),
        ("diff", "@@ -1 +1 @@\n-old\n+new"),
        ("patch", "-old\n+new"),
        ("RUST", "fn main() {}"),
    ] {
        let doc = document(&format!("```{language}\n{sample}\n```"));
        assert_eq!(doc.blocks.len(), 1, "{language}");
        let block = &doc.blocks[0];
        assert_eq!(block.kind, Some(Kind::Code), "{language}");
        assert_eq!(block.text, format!("{sample}\n"), "{language}");
        assert!(!block.marks.is_empty(), "{language}");
        valid_spans(&block.text, &block.marks);
    }
}

#[test]
fn unknown_unlabelled_indented_and_unclosed_code_preserve_source() {
    for body in [
        "```unknown\na | b\n--- | ---\n```",
        "```\na | b\n--- | ---\n```",
        "    a | b\n    --- | ---",
    ] {
        let doc = document(body);
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].kind, Some(Kind::Code));
        assert_eq!(doc.blocks[0].text.trim_end(), "a | b\n--- | ---");
        assert!(doc.blocks[0].marks.is_empty());
    }
    let doc = document("```rust\nfn main() {");
    assert_eq!(doc.blocks[0].text, "fn main() {");
}

#[test]
fn raw_html_and_dangerous_links_never_create_active_content() {
    let doc = document(
        "<script>run()</script>\n\n安全 <b>文本</b> [危险](javascript:alert) [本机](file:///private.txt)\n\n![替代文字](https://example.test/image.png)",
    );
    assert_eq!(doc.blocks.len(), 3);
    assert_eq!(doc.blocks[0].text.trim_end(), "<script>run()</script>");
    assert!(doc.blocks[0].links.is_empty());
    assert_eq!(doc.blocks[1].text, "安全 <b>文本</b> 危险 本机");
    assert!(safe_links(doc.blocks[1].links.clone()).is_empty());
    assert_eq!(
        doc.blocks[2].text,
        "▧ [替代文字] (https://example.test/image.png)"
    );
    assert!(doc.blocks[2].links.is_empty());
    // The model stores no active image element, filesystem or network handle.
}

#[test]
fn image_alt_links_and_enclosing_links_leave_image_labels_inert() {
    for body in [
        "![替代 [伪链接](https://example.test/alt)](https://example.test/image)",
        "![<https://example.test/alt>](https://example.test/image)",
        "[![替代文字](https://example.test/image)](https://example.test/outer)",
        "- ![列表图片](https://example.test/image)",
    ] {
        let doc = document(body);
        assert_eq!(doc.blocks.len(), 1, "{body}");
        assert!(doc.blocks[0].links.is_empty(), "{body}");
        assert!(doc.blocks[0].text.starts_with("▧ ["), "{body}");
        valid_spans(&doc.blocks[0].text, &doc.blocks[0].marks);
    }
    let doc =
        document("[前 ![替代文字](https://example.test/image) 后](https://example.test/outer)");
    let block = &doc.blocks[0];
    assert_eq!(block.links.len(), 2);
    assert_eq!(&block.text[block.links[0].0.clone()], "前 ");
    assert_eq!(&block.text[block.links[1].0.clone()], " 后");
    assert!(block.links.iter().all(|(_, url)| url.ends_with("/outer")));
}

#[test]
fn nested_links_keep_composed_nonoverlapping_styles() {
    let doc = document("[**粗 *斜 `码`* 体**](https://example.test) 尾");
    let block = &doc.blocks[0];
    assert_eq!(block.text, "粗 斜 码 体 尾");
    assert_eq!(block.links[0].0, 0.."粗 斜 码 体".len());
    valid_spans(&block.text, &block.marks);
    let at = block.text.find('码').unwrap();
    let style = block.marks.iter().find(|(r, _)| r.contains(&at)).unwrap().1;
    assert_eq!(style.font_weight, Some(FontWeight::BOLD));
    assert_eq!(style.font_style, Some(FontStyle::Italic));
    assert!(style.background_color.is_some());
    assert!(style.color.is_some());
}

#[test]
fn list_continuations_and_code_fences_keep_item_gutters_and_source() {
    let doc = document(
        "10. 第一段\n\n    第二段\n\n    ~~~~rust extra\n    fn main() {\n        println!(\"中文\");\n    }\n    ~~~~\n\n    - 内层\n\n    末段\n\n11. 下一项\n\n结束",
    );
    let texts: Vec<_> = doc.blocks.iter().map(|b| b.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "第一段",
            "第二段",
            "fn main() {\n    println!(\"中文\");\n}\n",
            "内层",
            "末段",
            "下一项",
            "结束"
        ]
    );
    let widths: Vec<_> = doc.blocks.iter().map(|b| b.list_marker_chars).collect();
    assert_eq!(widths, [3, 3, 3, 1, 3, 3, 0]);
    assert_eq!(doc.blocks[0].marker.as_deref(), Some("10."));
    assert_eq!(doc.blocks[5].marker.as_deref(), Some("11."));
    assert_eq!(doc.blocks[2].kind, Some(Kind::Code));
    assert_eq!(doc.blocks[2].language, "rust");
    assert!(doc.blocks[2].marker.is_none());
    assert_eq!(doc.blocks[3].indent, 1);
    assert_eq!(doc.blocks[4].indent, 0);
}

#[test]
fn oversized_link_targets_are_not_truncated_into_active_destinations() {
    let destination = format!("https://example.test/{}", "a".repeat(MAX_URL_BYTES));
    let doc = document(&format!("[过长]({destination})"));
    assert_eq!(doc.blocks[0].text, "过长");
    assert!(doc.blocks[0].links.is_empty());
}

#[test]
fn gfm_literal_urls_www_and_email_keep_utf8_ranges_and_trailing_punctuation() {
    let doc = document(
        "中文 https://example.test/路径?q=值, (https://example.test/a_(b)). www.example.test/path! user.name+tag@example.test; 尾",
    );
    let block = &doc.blocks[0];
    let labels: Vec<_> = block
        .links
        .iter()
        .map(|(range, _)| &block.text[range.clone()])
        .collect();
    assert_eq!(
        labels,
        [
            "https://example.test/路径?q=值",
            "https://example.test/a_(b)",
            "www.example.test/path",
            "user.name+tag@example.test"
        ]
    );
    assert_eq!(block.links[2].1, "http://www.example.test/path");
    assert_eq!(block.links[3].1, "mailto:user.name+tag@example.test");
    valid_spans(&block.text, &block.marks);
    assert!(block.text.ends_with("; 尾"));
}

#[test]
fn literal_links_skip_code_images_existing_links_and_raw_html() {
    let doc = document(
        "`https://code.test` [https://label.test](https://target.test) ![www.image.test](https://image.test/pic) <https://angle.test>\n\n```text\nhttps://fence.test\n```\n\n<div>https://html.test</div>",
    );
    assert_eq!(doc.blocks[0].links.len(), 2);
    assert_eq!(doc.blocks[0].links[0].1, "https://target.test");
    assert_eq!(doc.blocks[0].links[1].1, "https://angle.test");
    assert!(doc.blocks[1].links.is_empty());
    assert!(doc.blocks[2].links.is_empty());
}

#[test]
fn literal_links_in_styled_table_cells_do_not_steal_neighbor_bytes() {
    let doc = document(
        "| 中文 | 地址 |\n| --- | --- |\n| 前列 | **www.example.test** 与 user@example.test |",
    );
    let cell = &doc.blocks[1].cells[1];
    assert_eq!(cell.links.len(), 2);
    assert_eq!(&cell.text[cell.links[0].0.clone()], "www.example.test");
    assert_eq!(&cell.text[cell.links[1].0.clone()], "user@example.test");
    valid_spans(&cell.text, &cell.marks);
    assert_eq!(cell.marks[0].1.font_weight, Some(FontWeight::BOLD));
}

#[test]
fn literal_links_reject_embedded_protocols_and_invalid_domains() {
    let doc = document(
        "badwww.example.test file://www.example.test javascript:https://example.test www.bad_host.test https://bad_host.test a@b.test_bad",
    );
    assert!(doc.blocks[0].links.is_empty());
    let punctuation = document("https://example.test/a)))... https://example.test/a&amp;");
    let block = &punctuation.blocks[0];
    assert_eq!(block.links.len(), 2);
    assert_eq!(
        &block.text[block.links[0].0.clone()],
        "https://example.test/a"
    );
    assert_eq!(
        &block.text[block.links[1].0.clone()],
        "https://example.test/a&"
    );
}

#[test]
fn heading_fragments_match_master_unicode_duplicates_and_rendered_table_indices() {
    let doc = document(
        "[跳转](#中文-标题-1)\n\n| 表头 |\n| --- |\n| 一 |\n| 二 |\n\n# 中文 *标题*！\n\n## 中文 标题！\n\n# A  B_连-接😀\n\n# !!!\n\n# !!!",
    );
    let headings = navigation::headings(&doc.blocks);
    assert_eq!(navigation::target("#中文-标题", &headings), Some(2));
    assert_eq!(navigation::target("#中文-标题-1", &headings), Some(3));
    assert_eq!(navigation::target("#a--b_连-接", &headings), Some(4));
    assert_eq!(navigation::target("#-1", &headings), Some(6));
    assert_eq!(navigation::target("#", &headings), Some(0));
    assert_eq!(navigation::target("#不存在", &headings), None);
    assert_eq!(
        navigation::target("#%E4%B8%AD%E6%96%87-%E6%A0%87%E9%A2%98", &headings),
        Some(2)
    );
    assert_eq!(doc.blocks[0].links[0].1, "#中文-标题-1");
}

#[test]
fn internal_fragments_reject_malformed_encoding_controls_and_external_paths() {
    for invalid in [
        "#%",
        "#%2",
        "#%GG",
        "#%FF",
        "#a%00b",
        "#a%0Ab",
        "#a\nb",
        "relative.md#x",
        "//example.test/#x",
        "javascript:#x",
    ] {
        assert!(navigation::fragment(invalid).is_none(), "{invalid:?}");
    }
    assert_eq!(navigation::fragment("#a%2520b").as_deref(), Some("a%20b"));
    assert_eq!(navigation::fragment("#a+b").as_deref(), Some("a+b"));
    assert_eq!(navigation::fragment("#中文").as_deref(), Some("中文"));
}

#[test]
fn inline_and_display_math_keep_delimiters_and_pure_tex_ranges() {
    let doc = document("前文 $x^2$ 后文\n\n$$\n\\frac{a}{b}\n$$\n\n尾部");
    assert_eq!(doc.blocks.len(), 3);
    let inline = &doc.blocks[0];
    assert_eq!(inline.text, "前文 $x^2$ 后文");
    assert_eq!(inline.formulas.len(), 1);
    assert_eq!(&inline.text[inline.formulas[0].range.clone()], "$x^2$");
    assert_eq!(inline.formulas[0].source, "x^2");
    assert!(!inline.formulas[0].display);
    let display = &doc.blocks[1];
    assert_eq!(display.kind, Some(Kind::DisplayMath));
    assert_eq!(display.text, "$$\n\\frac{a}{b}\n$$");
    assert_eq!(display.formulas.len(), 1);
    assert_eq!(display.formulas[0].source, "\n\\frac{a}{b}\n");
    assert!(display.formulas[0].display);
    assert_eq!(doc.blocks[2].text, "尾部");
}

#[test]
fn math_in_tables_is_cell_local_and_code_fences_remain_plain_source() {
    let doc = document(
        "| 公式 | 普通 |\n| --- | --- |\n| 前 $x$ 后 | `\n $not_math$\n` |\n\n```tex\n$code_not_math$\n```",
    );
    let cell = &doc.blocks[1].cells[0];
    assert_eq!(cell.formulas.len(), 1);
    assert_eq!(&cell.text[cell.formulas[0].range.clone()], "$x$");
    assert_eq!(cell.formulas[0].source, "x");
    let code = doc.blocks.last().unwrap();
    assert_eq!(code.kind, Some(Kind::Code));
    assert_eq!(code.formulas.len(), 0);
    assert!(code.text.contains("$code_not_math$"));
}

#[test]
fn formula_budget_falls_back_to_visible_marked_source_after_sixty_four() {
    let source = std::iter::repeat_n("$x$", MAX_FORMULAS + 1)
        .collect::<Vec<_>>()
        .join(" ");
    let doc = document(&source);
    assert_eq!(doc.blocks[0].formulas.len(), MAX_FORMULAS);
    assert!(doc.limited);
    assert!(doc.blocks[0].text.contains("$x$"));
    assert_eq!(doc.blocks[0].formulas[0].source, "x");
}

#[test]
fn byte_block_and_event_limits_report_truncation_with_valid_utf8() {
    let large = document(&"中".repeat(MAX_BYTES));
    assert!(large.limited);
    assert!(large.blocks[0].text.len() <= MAX_BYTES);
    let many = document(&"段落\n\n".repeat(MAX_BLOCKS + 2));
    assert!(many.limited);
    assert_eq!(many.blocks.len(), MAX_BLOCKS);
    let dense = document(&"*x* ".repeat(MAX_EVENTS));
    assert!(dense.limited);
    for block in dense.blocks {
        valid_spans(&block.text, &block.marks);
    }
    assert!(document("").blocks.is_empty());
    assert!(!document("").limited);
}
