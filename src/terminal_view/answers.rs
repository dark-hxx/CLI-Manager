use crate::{style::*, subagents::Source, workspace::Workspace};
use gpui::{ClipboardItem, Context, Div, ScrollEvent, ScrollHandle, prelude::*, px, rgb};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

type Stamp = (u64, SystemTime);
struct Answers {
    stamp: Stamp,
    items: Vec<String>,
    limited: bool,
}

fn read(
    source: &Source,
    stamp: Option<Stamp>,
    current: impl Fn() -> bool,
) -> Result<Option<Answers>, ()> {
    if !current() {
        return Err(());
    }
    let Some(tail) = source.answer_tail(stamp).map_err(|_| ())? else {
        return Ok(None);
    };
    let (items, truncated) = crate::session_history::assistant_answers(
        source.tool,
        &source.parent,
        tail.text.as_bytes(),
        current,
    )
    .ok_or(())?;
    Ok(Some(Answers {
        stamp: tail.stamp,
        items,
        limited: tail.limited || truncated,
    }))
}

pub(super) struct Panel {
    pub(super) source: Source,
    pub(super) ratio: f32,
    lifetime: Arc<()>,
    answers: Option<Answers>,
    error: bool,
    font: u8,
    selected: usize,
    list_open: bool,
    scroll: ScrollHandle,
}

impl Panel {
    fn new(source: Source, font: u8) -> Self {
        Self {
            source,
            ratio: 0.5,
            lifetime: Arc::new(()),
            answers: None,
            error: false,
            font,
            selected: 0,
            list_open: false,
            scroll: ScrollHandle::new(),
        }
    }
    fn select(&mut self, index: usize) {
        self.selected = index;
        self.list_open = false;
        self.scroll = ScrollHandle::new();
    }
    fn accept(&mut self, result: Result<Option<Answers>, ()>) -> bool {
        match result {
            Ok(Some(answers)) => {
                // 阅读旧回答时，即使截断窗口移动，也不要悄悄切到其他内容。
                let prior = self
                    .answers
                    .as_ref()
                    .filter(|a| self.selected + 1 < a.items.len())
                    .and_then(|a| a.items.get(self.selected));
                let index = prior
                    .and_then(|old| answers.items.iter().position(|s| s == old))
                    .unwrap_or_else(|| answers.items.len().saturating_sub(1));
                if self
                    .answers
                    .as_ref()
                    .and_then(|a| a.items.get(self.selected))
                    != answers.items.get(index)
                {
                    self.select(index);
                } else {
                    self.selected = index;
                }
                self.answers = Some(answers);
                self.error = false;
                true
            }
            Ok(None) => false,
            Err(()) => {
                self.answers = None;
                self.list_open = false;
                !std::mem::replace(&mut self.error, true)
            }
        }
    }
}

fn unwrap_markdown(text: &str) -> &str {
    if let Some((head, body)) = text.trim().split_once('\n')
        && matches!(head.trim(), "```md" | "```markdown")
        && let Some(contents) = body.strip_suffix("\n```")
    {
        return contents;
    }
    text
}

impl Workspace {
    pub(super) fn preview_source(&self, id: u64) -> Option<&Source> {
        let source = self.agents.linked_source(id)?;
        self.agent_can_link(id, source).then_some(source)
    }

    pub(super) fn answers_mut(&mut self, id: u64) -> Option<&mut Panel> {
        self.tabs
            .iter_mut()
            .find(|t| t.id == id)?
            .preview
            .panel
            .as_mut()
    }

    pub(super) fn toggle_answers(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(source) = self.preview_source(id).cloned() else {
            return;
        };
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if tab
            .preview
            .panel
            .take()
            .is_some_and(|panel| panel.source == source)
        {
            cx.notify();
            return;
        }
        self.refresh_answers(id, cx);
    }

    fn refresh_answers(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(source) = self.preview_source(id).cloned() else {
            return;
        };
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        let mut panel = Panel::new(source.clone(), self.prefs.font_size.clamp(8, 32));
        if let Some(old) = tab.preview.panel.as_ref().filter(|p| p.source == source) {
            panel.font = old.font;
            panel.ratio = old.ratio;
        }
        let life = Arc::downgrade(&panel.lifetime);
        tab.preview.panel = Some(panel);
        cx.notify();
        cx.spawn(async move |view, cx| {
            while life.strong_count() > 0 {
                let Ok(active) = view.update(cx, |ui, cx| {
                    if ui.preview_source(id) != Some(&source) {
                        if let Some(tab) = ui.tabs.iter_mut().find(|t| t.id == id) {
                            tab.preview.panel = None;
                            cx.notify();
                        }
                        return None;
                    }
                    if !ui.visible(id) {
                        return None;
                    }
                    ui.answers_mut(id)
                        .map(|p| p.answers.as_ref().map(|a| a.stamp))
                }) else {
                    break;
                };
                if let Some(stamp) = active {
                    let input = source.clone();
                    let token = life.clone();
                    let result = cx
                        .background_executor()
                        .spawn(async move { read(&input, stamp, || token.strong_count() > 0) })
                        .await;
                    if life.strong_count() == 0 {
                        break;
                    }
                    let _ = view.update(cx, |ui, cx| {
                        if ui.visible(id)
                            && ui.preview_source(id) == Some(&source)
                            && let Some(panel) = ui.answers_mut(id)
                            && panel.accept(result)
                        {
                            cx.notify();
                        }
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(1800))
                    .await;
            }
        })
        .detach();
    }

    pub(super) fn answer_panel(&self, id: u64, panel: &Panel, p: Theme, cx: &Context<Self>) -> Div {
        let items = panel
            .answers
            .as_ref()
            .map(|s| s.items.as_slice())
            .unwrap_or_default();
        let selected = panel.selected;
        let content = items.get(selected);
        let label = if panel.error {
            self.t(
                "读取失败，请检查关联会话与历史来源",
                "Check the linked session and history source",
            )
        } else if panel.answers.is_none() {
            self.t("正在读取…", "Loading…")
        } else {
            self.t("暂无助手回答", "No assistant replies yet")
        };
        col()
            .min_w_0()
            .overflow_hidden()
            .bg(rgb(p.panel))
            .text_color(rgb(p.text))
            .child(
                row()
                    .flex_none()
                    .px(px(6.))
                    .h(px(40.))
                    .gap(px(4.))
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .child(
                        p.button(("answer-select", id), "")
                            .child(format!(
                                "{} {}/{}  ⌄",
                                self.t("回答", "Reply"),
                                if content.is_some() { selected + 1 } else { 0 },
                                items.len()
                            ))
                            .min_w_0()
                            .truncate()
                            .when(!items.is_empty(), |el| {
                                el.on_click(cx.listener(move |ui, _, _, cx| {
                                    if let Some(panel) = ui.answers_mut(id) {
                                        panel.list_open = !panel.list_open;
                                        cx.notify();
                                    }
                                }))
                            }),
                    )
                    .child(gpui::div().flex_1())
                    .when(content.is_some(), |el| {
                        el.child(
                            p.icon_button(("copy-answer", id), COPY)
                                .tooltip(p.tip(self.t("复制 Markdown", "Copy Markdown")))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if let Some(panel) = ui.answers_mut(id)
                                        && let Some(body) = panel
                                            .answers
                                            .as_ref()
                                            .and_then(|a| a.items.get(panel.selected))
                                    {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            unwrap_markdown(body).to_owned(),
                                        ));
                                        ui.show(ui.t("已复制回答", "Reply copied"), cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        p.icon_button(("refresh-answer", id), REFRESH)
                            .tooltip(p.tip(self.t("刷新回答", "Refresh replies")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.refresh_answers(id, cx);
                            })),
                    )
                    .child(
                        p.icon_button(("close-answer", id), CROSS)
                            .tooltip(p.tip(self.t("关闭预览", "Close preview")))
                            .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_answers(id, cx))),
                    ),
            )
            .when(panel.list_open, |el| {
                el.child(
                    col()
                        .id(("answer-list", id))
                        .min_h_0()
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .children(items.iter().enumerate().rev().map(|(i, body)| {
                            text(
                                format!(
                                    "{}  {}",
                                    i + 1,
                                    body.lines()
                                        .next()
                                        .unwrap_or("")
                                        .chars()
                                        .take(80)
                                        .collect::<String>()
                                ),
                                13.,
                                p.text,
                            )
                            .id(("reply", i))
                            .truncate()
                            .flex_none()
                            .px(px(10.))
                            .py(px(6.))
                            .cursor_pointer()
                            .when(i == selected, |el| el.bg(rgb(p.active)))
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    if let Some(panel) = ui.answers_mut(id) {
                                        panel.select(i);
                                        cx.notify();
                                    }
                                },
                            ))
                        })),
                )
            })
            .when(panel.answers.as_ref().is_some_and(|s| s.limited), |el| {
                el.child(
                    text(
                        self.t("仅显示近期可读内容", "Recent readable content only"),
                        11.,
                        p.sub,
                    )
                    .px(px(12.)),
                )
            })
            .child(
                col()
                    .id(("answer-content", id))
                    .min_h_0()
                    .flex_1()
                    .track_scroll(&panel.scroll)
                    .overflow_y_scroll()
                    .on_scroll(cx.listener(move |ui, e: &ScrollEvent, _, cx| {
                        if e.modifiers.control
                            && let Some(panel) = ui.answers_mut(id)
                        {
                            let delta = f32::from(e.delta.pixel_delta(px(18.)).y);
                            panel.font = panel
                                .font
                                .saturating_add_signed(delta.signum() as i8)
                                .clamp(8, 32);
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }))
                    .child(
                        col()
                            .flex_none()
                            .px(px(14.))
                            .py(px(12.))
                            .gap(px(9.))
                            .when(content.is_none(), |el| el.child(text(label, 13., p.sub)))
                            .when_some(content, |el, body| {
                                el.children(crate::subagents::markdown(
                                    unwrap_markdown(body),
                                    self.prefs.appearance.mono_font(),
                                    p,
                                    panel.font as f32,
                                ))
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tool;
    use serde_json::json;
    use std::{fs, io::Write, path::Path};

    fn fixture(root: &Path) -> Source {
        let id = "12345678-1234-1234-1234-123456789abc";
        Source {
            tool: Tool::Codex,
            root: root.to_owned(),
            cwd: root.to_owned(),
            parent: id.into(),
            file: root.join(format!("rollout-{id}.jsonl")),
        }
    }

    fn message(role: &str, body: &str) -> String {
        json!({"type":"response_item", "payload":{"type":"message","role":role,
            "content":[{"type":"output_text", "text":body}]}})
        .to_string()
    }

    #[test]
    fn preview_tracks_only_complete_assistant_replies_in_linked_session() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let source = fixture(root.path());
        let header =
            json!({"type":"session_meta","payload":{"id":source.parent, "cwd":source.cwd}});
        let mut log = fs::File::create(&source.file)?;
        writeln!(log, "{header}")?;
        writeln!(log, "{}", message("user", "问题"))?;
        writeln!(log, "{}", message("tool", "工具"))?;
        write!(log, "{}", message("assistant", "回答"))?;
        let empty = read(&source, None, || true).unwrap().unwrap();
        assert!(empty.items.is_empty());
        assert!(read(&source, Some(empty.stamp), || true).unwrap().is_none());
        writeln!(log)?;
        let loaded = read(&source, Some(empty.stamp), || true).unwrap().unwrap();
        assert_eq!(loaded.items, ["回答"]);
        assert!(!loaded.limited);
        assert!(read(&source, None, || false).is_err());
        let mut other = source.clone();
        other.cwd = tempfile::tempdir()?.path().to_owned();
        assert!(read(&other, None, || true).is_err());
        let mismatch = json!({"type":"session_meta","payload":{"id":"01234567-abcd-4321-8abc-000000000000", "cwd":source.cwd}});
        writeln!(log, "{mismatch}")?;
        assert!(read(&source, None, || true).is_err());
        Ok(())
    }

    #[test]
    fn preview_follows_latest_unless_reading_earlier_reply_and_clears_on_error() {
        let mut panel = Panel::new(fixture(Path::new(".")), 14);
        let answers = |replies: &[&str]| {
            Ok(Some(Answers {
                items: replies.iter().map(|s| s.to_string()).collect(),
                limited: false,
                stamp: (0, SystemTime::UNIX_EPOCH),
            }))
        };
        assert!(panel.accept(answers(&["first", "second"])));
        assert_eq!(panel.selected, 1);
        panel.accept(answers(&["first", "second", "third"]));
        assert_eq!(panel.selected, 2);
        panel.select(1);
        panel.accept(answers(&["second", "third", "fourth"]));
        assert_eq!(panel.selected, 0);
        assert!(!panel.accept(Ok(None)));
        assert!(panel.accept(Err(())));
        assert!(panel.answers.is_none() && panel.error);
        assert!(!panel.accept(Err(())));
        let token = Arc::downgrade(&panel.lifetime);
        drop(panel);
        assert!(token.upgrade().is_none());
    }

    #[test]
    fn preview_unwraps_markdown_documents_but_not_code_samples() {
        assert_eq!(unwrap_markdown("```markdown\n# 标题\n```"), "# 标题");
        let sample = "```rust\nfn main() {}\n```";
        assert_eq!(unwrap_markdown(sample), sample);
    }
}
