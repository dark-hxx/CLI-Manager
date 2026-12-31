use super::*;
use crate::model::Tool;

fn past(texts: &[&str]) -> Vec<Past> {
    let said = |text: &&str| Past {
        text: (*text).into(),
        pasted: Vec::new(),
    };
    texts.iter().map(said).collect()
}

#[test]
fn recall_uses_byte_budget_and_restores_draft() {
    let mut composer = Composer::default();
    for i in 0..140 {
        composer.insert(&format!("message-{i}"));
        composer.take();
    }
    composer.insert("draft");
    for _ in 0..140 {
        assert!(composer.browse(true));
    }
    assert_eq!(composer.text(), "message-0");
    for _ in 0..140 {
        assert!(composer.browse(false));
    }
    assert_eq!(composer.text(), "draft");
    for i in 0..12 {
        composer.insert(&format!("{i}{}", "a".repeat(MAX_TEXT - 1024)));
        composer.take();
    }
    assert!(composer.history_bytes <= MAX_KEPT && composer.history.len() < 140);
}

#[test]
fn full_attachment_cache_never_discards_active_references() {
    let mut c = Composer::default();
    for i in 0..MAX_FILES {
        assert!(c.attach("x", format!("@file{i}"), Kind::File, 0));
    }
    let before = c.text().to_owned();
    assert!(!c.attach("other", "@extra".into(), Kind::File, 0));
    assert_eq!(c.text(), before);
    let sent = c.take();
    assert!(sent.contains("@file0 ") && !sent.contains("[img"));
    assert!(c.attach("other", "@extra".into(), Kind::File, 0));
}

#[test]
fn attachments_become_references_with_spaces_and_back() {
    let mut composer = Composer::default();
    let shown = |composer: &Composer, text: &str| composer.caption(text, "图片");
    composer.insert("看这张");
    let picture = Kind::Picture("C:/a b/1.png".into());
    composer.attach("图片 1", "@\"C:/a b/1.png\"".into(), picture, 9);
    composer.insert("和");
    composer.attach("说明.md", "@docs/说明.md".into(), Kind::File, 0);
    let draft = "看这张 [图片 1] 和 [说明.md] ";
    assert_eq!(shown(&composer, composer.text()), draft);
    let sent = composer.take();
    assert_eq!(sent, "看这张 @\"C:/a b/1.png\" 和 @docs/说明.md ");
    assert!(composer.blank());
    assert_eq!(shown(&composer, &sent), draft);
    composer.insert("新的");
    composer.restore(sent.clone());
    let text = composer.text().to_owned();
    assert_eq!(shown(&composer, &text), format!("{draft}\n新的"));
    // 占位与发出去的写法指的是同一张图；其他文件不算图片。
    for text in [&text, &sent] {
        let pictures = composer.pictures(text);
        assert_eq!(pictures.len(), 1);
        assert!(text.contains(&pictures[0].mention));
    }
    composer.detach(&composer.pictures(&text)[0].mention.clone());
    assert_eq!(
        shown(&composer, composer.text()),
        "看这张 和 [说明.md] \n新的"
    );
    assert!(composer.pictures(composer.text()).is_empty());
}

#[test]
fn a_pill_behaves_like_one_character() {
    let mut composer = Composer::default();
    for path in ["/a/1.png", "/b/1.png"] {
        composer.attach("图片 1", path.into(), Kind::Picture(path.into()), 0);
    }
    // 同名的两张图各有自己的占位，按先后编号。
    let pills = composer.pills(composer.text(), "图片");
    let labels: Vec<_> = pills.iter().map(|pill| pill.label.as_str()).collect();
    assert_eq!(labels, ["图片 1", "图片 2"]);
    let (first, second) = (pills[0].range.clone(), pills[1].range.clone());
    assert!(
        composer.text()[first.clone()]
            .bytes()
            .all(|b| b.is_ascii_graphic())
    );
    // 光标从哪边进来，就从另一边出去。
    composer.buffer.jump(first.start + 1, false);
    composer.settle(|_| true);
    assert_eq!(composer.buffer.caret, first.end);
    composer.buffer.jump(second.start, false);
    composer.buffer.jump(second.end - 1, true);
    composer.settle(|_| false);
    assert_eq!(composer.buffer.selection(), second.start..second.start);
    // 去掉第一张，剩下的那张改叫「图片 1」。
    composer.detach(&pills[0].token);
    assert_eq!(composer.caption(composer.text(), "图片"), "[图片 1] ");
    // 同一个文件再附一次，仍是同一张。
    composer.attach(
        "图片 1",
        "/b/1.png".into(),
        Kind::Picture("/b/1.png".into()),
        0,
    );
    assert_eq!(composer.take().trim(), "/b/1.png /b/1.png");
}

#[test]
fn a_reference_follows_the_cli_and_project() {
    let project = Path::new("/work/项目");
    let inside = project.join("src/a b.rs");
    let outside = Path::new("/tmp/1.png");
    let refer =
        |tool, path: &Path, folder| reference(cli::adapter(tool)?, path, folder, project, None);
    let claude = |path: &Path| refer(Tool::Claude, path, false);
    assert_eq!(claude(&inside).as_deref(), Some("@\"src/a b.rs\""));
    assert_eq!(claude(outside).as_deref(), Some("@/tmp/1.png"));
    let codex = |path: &Path| refer(Tool::Codex, path, false);
    // 图片要单独粘贴，引号让它从文字里分得出来。
    assert_eq!(codex(outside).as_deref(), Some("\"/tmp/1.png\""));
    let picture = project.join("a.png");
    assert_eq!(
        codex(&picture),
        Some(format!("\"{}\"", picture.to_str().unwrap()))
    );
    // 其他文件与它自己补全的一样，写相对路径。
    assert_eq!(codex(&inside).as_deref(), Some("'src/a b.rs'"));
    let folder = project.join("src");
    assert_eq!(refer(Tool::Claude, &folder, true).as_deref(), Some("@src/"));
    assert_eq!(refer(Tool::Codex, &folder, true).as_deref(), Some("src/"));
    assert_eq!(claude(Path::new("/tmp/a\nb")), None);
    assert_eq!(claude(Path::new("/tmp/a\"b")), None);
}

#[test]
fn history_returns_to_the_unsent_draft() {
    let mut composer = Composer::default();
    for text in ["一", "二", "二"] {
        composer.insert(text);
        composer.take();
    }
    assert_eq!(composer.history, ["一", "二"]);
    composer.insert("草稿");
    assert!(composer.browse(true) && composer.text() == "二");
    assert!(composer.browse(true) && composer.text() == "一");
    assert!(composer.browse(true) && composer.text() == "一");
    assert!(composer.browse(false) && composer.browse(false));
    assert_eq!(composer.text(), "草稿");
    assert!(!composer.browse(false));
}

#[test]
fn earlier_messages_from_the_cli_come_before_what_was_sent_here() {
    let mut composer = Composer::default();
    assert!(composer.forgetful() && !composer.browse(true));
    composer.insert("这里发的");
    composer.take();
    composer.remember(past(&["很早", "两行\n第二行"]));
    for text in ["这里发的", "两行\n第二行", "很早", "很早"] {
        assert!(composer.browse(true));
        assert_eq!(composer.text(), text);
    }
    // 翻看时不换列表。
    composer.remember(Vec::new());
    assert!(composer.browse(false) && composer.text() == "两行\n第二行");
    assert!(composer.edge());
    assert!(composer.browse(false) && composer.browse(false) && composer.text().is_empty());
    // CLI 已经记下这里发的那句，不重复出现。
    composer.remember(past(&["很早", "这里发的"]));
    assert!(composer.browse(true) && composer.text() == "这里发的");
    assert!(composer.browse(true) && composer.text() == "很早");
}

#[test]
fn a_long_paste_becomes_a_pill_and_keeps_every_line() {
    let label = |body: &str| paste_label(body, true);
    let mut composer = Composer::default();
    // 短的照常留在文字里。
    assert!(composer.paste("一\n二\n三", label));
    assert_eq!(composer.text(), "一\n二\n三");
    composer.set("");
    let log = (0..300).map(|i| format!("  报错 {i} src/net\n"));
    let log: String = log.collect();
    composer.insert("帮我看这个：");
    assert!(composer.paste(&log, label));
    composer.insert("先看 ");
    composer.attach("net", "src/net".into(), Kind::Folder, 0);
    let draft = "帮我看这个： [已粘贴 300 行] 先看 [net] ";
    assert_eq!(composer.caption(composer.text(), "图片"), draft);
    let sent = composer.take();
    let body = log.trim_end();
    assert_eq!(sent, format!("帮我看这个：\n{body}\n先看 src/net "));
    // 贴上来的那一段原样认得出来，里面碰巧有的路径不算引用。
    let pastes = composer.pastes(&sent);
    assert_eq!(pastes.len(), 1);
    assert_eq!(&sent[pastes[0].clone()], body);
    assert_eq!(
        composer.caption(&sent, "图片"),
        "帮我看这个：\n[已粘贴 300 行]\n先看 [net] "
    );
    assert!(composer.readable(&sent, "图片").contains("报错 299"));
    // 翻出来仍是小胶囊，发出去还是同样的内容。
    assert!(composer.browse(true));
    assert!(composer.text().len() < 200);
    assert!(composer.take() == sent);
    // 开头的缩进也留着，单独一段时同样认得出来。
    assert!(composer.paste(&log, label));
    assert!(composer.take().trim_end() == body);
    assert!(composer.browse(true) && composer.text().len() < 40);
    composer.set("");
    // 展开后可以接着改。
    assert!(composer.paste(&log, label));
    let token = composer.pills(composer.text(), "图片")[0].token.clone();
    assert_eq!(composer.pasted(&token), Some(body));
    composer.unfold(&token);
    assert_eq!(composer.text().trim_end(), body);
    // 附件太多时先忘掉用不上的，正文里的不动。
    composer.set("");
    assert!(composer.paste(&log, label));
    for i in 0..MAX_FILES * 2 {
        let _ = composer.register("a", format!("/a/{i}"), Kind::File, 0);
    }
    assert!(composer.files.len() <= MAX_FILES);
    assert!(composer.take().trim_end() == body);
    // 一条消息的总长有上限。
    assert!(composer.paste(&"长".repeat(MAX_TEXT / 6), label));
    assert!(!composer.paste(&"文".repeat(MAX_TEXT / 5), label));
}

#[test]
fn a_pasted_exclamation_mark_is_not_a_command() {
    let label = |body: &str| paste_label(body, true);
    let mut composer = Composer::default();
    assert!(composer.paste("! [rejected] main -> main\n", label));
    assert_eq!(composer.caption(composer.text(), "图片"), "[已粘贴 25 字] ");
    let sent = composer.take();
    assert_eq!(composer.pastes(&sent).first(), Some(&(0..25)));
    // 前面已经有字，或是自己打的，都照常。
    composer.insert("为什么 ");
    assert!(composer.paste("!x", label));
    assert_eq!(composer.text(), "为什么 !x");
    composer.set("");
    composer.insert("! git status");
    let sent = composer.take();
    assert!(composer.pastes(&sent).is_empty());
}

#[test]
fn a_path_inside_another_word_is_not_a_reference() {
    let mut composer = Composer::default();
    composer.attach("net", "src/net".into(), Kind::File, 0);
    composer.take();
    assert_eq!(
        composer.caption("src/network 和 src/net 与 xsrc/net", "图片"),
        "src/network 和 [net] 与 xsrc/net"
    );
}

#[test]
fn typed_mentions_get_a_closing_space() {
    let mut composer = Composer::default();
    composer.insert("看 @src/main.rs");
    assert_eq!(composer.take(), "看 @src/main.rs ");
    composer.insert("邮件 a@b.c");
    assert_eq!(composer.take(), "邮件 a@b.c");
}
