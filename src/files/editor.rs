use super::text_buffer::{Buffer, columns};
use super::*;
use crate::{
    model::Panel,
    style::{CHECK, CROSS},
    workspace::Page,
};
use gpui::{
    ElementInputHandler, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, ScrollStrategy,
    canvas, point,
};

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Key {
    project: u64,
    root: PathBuf,
    path: PathBuf,
}

pub(super) struct Draft {
    buffer: Buffer,
    error: Option<Issue>,
    discard: bool,
    saving: bool,
    scroll: UniformListScrollHandle,
}

impl Draft {
    fn reveal(&self) {
        self.buffer.reveal_in(&self.scroll);
    }
    fn position(&self, row: usize, x: f32) -> usize {
        self.buffer.position_in(&self.scroll, row, x)
    }
}
impl Buffer {
    fn gutter(&self) -> f32 {
        if self.notes {
            11.
        } else if self.memory {
            62.
        } else {
            44.
        }
    }
    pub(crate) fn line_height(&self) -> f32 {
        if self.memory && !self.notes { 18. } else { 21. }
    }
    pub(crate) fn reveal_in(&self, scroll: &UniformListScrollHandle) {
        let row = self.row();
        scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        let handle = scroll.0.borrow().base_handle.clone();
        let width = f32::from(handle.bounds().size.width);
        if width < 80. {
            return;
        }
        let x = columns(&self.text[self.lines[row].start..self.caret]) as f32 * 7.15;
        let offset = handle.offset();
        let left = -f32::from(offset.x);
        let next = if x < left {
            x
        } else {
            left.max(x - width + self.gutter() + 24.)
        };
        handle.set_offset(point(px(-next), offset.y));
    }

    pub(crate) fn position_in(
        &self,
        scroll: &UniformListScrollHandle,
        row: usize,
        x: f32,
    ) -> usize {
        let handle = scroll.0.borrow().base_handle.clone();
        let local =
            x - f32::from(handle.bounds().origin.x) - f32::from(handle.offset().x) - self.gutter();
        let line = &self.lines[row];
        let mut width = 0.;
        for (index, c) in self.text[line.clone()].char_indices() {
            let size = if c == '\t' {
                4.
            } else if c.is_ascii() {
                1.
            } else {
                2.
            } * 7.15;
            if local < width + size / 2. {
                return line.start + index;
            }
            width += size;
        }
        line.end
    }
}

impl Files {
    pub(crate) fn has_unsaved(&self, project: Option<u64>) -> bool {
        self.drafts.iter().any(|(key, d)| {
            project.is_none_or(|id| key.project == id) && (d.saving || d.buffer.dirty())
        })
    }
    pub(crate) fn discard_project(&mut self, id: u64) {
        self.drafts.retain(|key, _| key.project != id);
        if self.active_draft.as_ref().is_some_and(|k| k.project == id) {
            self.active_draft = None;
        }
    }
    pub(super) fn unsaved_below(&self, path: &Path) -> bool {
        self.drafts.iter().any(|(key, d)| {
            Some(key.project) == self.project
                && key.path.starts_with(path)
                && (d.saving || d.buffer.dirty())
        })
    }
    pub(super) fn current_draft(&self) -> Option<&Draft> {
        self.drafts.get(self.active_draft.as_ref()?)
    }
    fn draft_mut(&mut self) -> Option<&mut Draft> {
        self.drafts.get_mut(self.active_draft.as_ref()?)
    }
    pub(super) fn leave_draft(&mut self) {
        if let Some(key) = self.active_draft.take()
            && let Some(d) = self.drafts.get_mut(&key)
        {
            d.discard = false;
            if !d.saving && !d.buffer.dirty() {
                self.drafts.remove(&key);
            }
        }
    }
}

impl Workspace {
    pub(super) fn file_in_use(&self, path: &Path) -> bool {
        let Some(root) = self.project_dir() else {
            return true;
        };
        let target = root.join(path);
        self.files.drafts.iter().any(|(key, d)| {
            (d.saving || d.buffer.dirty()) && key.root.join(&key.path).starts_with(&target)
        })
    }
    pub(super) fn draft_link(&self, p: Theme, cx: &Context<Self>) -> Option<Div> {
        // The disk entry may no longer exist. Keep a way to recover its in-memory edits.
        let paths: Vec<_> = self
            .files
            .drafts
            .iter()
            .filter(|(key, d)| {
                Some(key.project) == self.project_id()
                    && Some(key.root.as_path()) == self.project_dir()
                    && d.buffer.dirty()
            })
            .map(|(key, _)| &key.path)
            .collect();
        if paths.is_empty() {
            return None;
        }
        let next = paths
            .iter()
            .position(|p| Some(*p) == self.files.selected.as_ref())
            .map_or(0, |i| (i + 1) % paths.len());
        let path = paths[next].clone();
        let label = format!(
            "{} {} · {}",
            self.t("草稿", "Drafts"),
            paths.len(),
            path.display()
        );
        Some(
            row().flex_none().child(
                row()
                    .id("open-draft")
                    .h(px(28.))
                    .px(px(10.))
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .bg(rgb(p.active))
                    .child(text(&label, 12., p.accent).truncate())
                    .tooltip(p.tip(label))
                    .on_click(cx.listener(move |ui, _, window, cx| {
                        if ui.files.writing {
                            return;
                        }
                        window.focus(&ui.focus, cx);
                        ui.reset_input();
                        ui.open_preview(path.clone(), cx);
                    })),
            ),
        )
    }

    fn text_file_key(&self, path: &Path) -> Option<Key> {
        Some(Key {
            project: self.project_id()?,
            root: self.project_dir()?.to_owned(),
            path: path.to_owned(),
        })
    }

    pub(super) fn resume_draft(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(key) = self.text_file_key(path) else {
            return false;
        };
        if !self.files.drafts.contains_key(&key) {
            return false;
        }
        self.files.active_draft = Some(key);
        self.files.pending = None;
        self.files.error = None;
        self.files.serial += 1;
        cx.notify();
        true
    }

    pub(super) fn edit_file_text(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.files.preview.as_deref() else {
            return;
        };
        let Some(key) = self.text_file_key(path) else {
            return;
        };
        let Some(doc) = self.files.document.as_ref() else {
            return;
        };
        if self.files.drafts.len() >= 12 {
            self.show(
                self.t(
                    "请先保存或放弃其他草稿（最多 12 份）",
                    "Save or discard another draft first (limit: 12)",
                ),
                cx,
            );
            return;
        }
        self.files
            .drafts
            .entry(key.clone())
            .or_insert_with(|| Draft {
                buffer: Buffer::new(doc.source.clone()),
                error: None,
                discard: false,
                saving: false,
                scroll: Default::default(),
            });
        self.reset_input();
        self.files.active_draft = Some(key);
        self.files.focused = true;
        cx.notify();
    }

    pub(super) fn insert_file_text(&mut self, value: &str) {
        if let Some(d) = self.files.draft_mut()
            && !d.saving
            && !d.discard
        {
            d.error = d.buffer.edit(value).err();
            d.reveal();
        }
    }

    fn cancel_file_text(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        let Some(d) = self.files.draft_mut() else {
            return;
        };
        if d.saving {
            return;
        }
        if d.buffer.dirty() && !confirmed {
            d.discard = true;
        } else if let Some(key) = self.files.active_draft.take() {
            self.files.drafts.remove(&key);
            self.preedit.clear();
            self.open_preview(key.path, cx);
        }
        cx.notify();
    }

    fn save_file_text(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.files.active_draft.clone() else {
            return;
        };
        if self.text_file_key(&key.path).as_ref() != Some(&key) || !self.preedit.is_empty() {
            return;
        }
        let Some(d) = self.files.draft_mut() else {
            return;
        };
        if d.saving || d.discard {
            return;
        }
        if !d.buffer.dirty() {
            self.cancel_file_text(true, cx);
            return;
        }
        d.saving = true;
        d.error = None;
        let original = d.buffer.original.clone();
        let text = d.buffer.text.clone();
        let task = cx.background_spawn(async move {
            let result = original.save(&key.root, &key.path, &text);
            (key, result)
        });
        cx.spawn(async move |this, cx| {
            let (key, result) = task.await;
            let _ = this.update(cx, |ui, cx| {
                let visible = ui.page == Page::Desk
                    && !ui.prefs.workspace_layout.panel_hidden
                    && ui.prefs.panel == Some(Panel::Files)
                    && ui.files.active_draft.as_ref() == Some(&key)
                    && ui.text_file_key(&key.path).as_ref() == Some(&key);
                let Some(d) = ui.files.drafts.get_mut(&key) else {
                    return;
                };
                if !d.saving {
                    return;
                }
                d.saving = false;
                if let Err(e) = result {
                    d.error = Some(e);
                } else {
                    ui.files.drafts.remove(&key);
                    if ui.files.active_draft.as_ref() == Some(&key) {
                        ui.files.active_draft = None;
                    }
                    if visible {
                        let focused = ui.files.focused;
                        ui.open_preview(key.path, cx);
                        ui.files.focused = focused;
                        ui.load_git(cx);
                        ui.show(ui.t("文件已保存", "File saved"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn file_text_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(d) = self.files.draft_mut() else {
            return false;
        };
        if d.saving {
            return true;
        }
        let name = key.key.as_str();
        let m = key.modifiers;
        if d.discard {
            if name == "escape" {
                d.discard = false;
            }
            if name == "enter" {
                self.cancel_file_text(true, cx);
            }
            cx.notify();
            return true;
        }
        let b = &mut d.buffer;
        match name {
            "escape" => self.cancel_file_text(false, cx),
            "s" if m.control => self.save_file_text(cx),
            "a" if m.control => b.select_all(),
            "c" | "x" if m.control => {
                let range = b.selection();
                if !range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(b.text[range].to_string()));
                    if name == "x" {
                        d.error = b.edit("").err();
                    }
                }
            }
            "v" if m.control => self.paste(cx),
            "z" | "y" if m.control => {
                b.history(name == "y" || m.shift);
                d.error = None;
            }
            "enter" => d.error = b.edit("\n").err(),
            "tab" => d.error = b.edit("\t").err(),
            "backspace" | "delete" => {
                if b.selection().is_empty() {
                    b.navigate(
                        if name == "backspace" { "left" } else { "right" },
                        true,
                        false,
                    );
                }
                d.error = b.edit("").err();
            }
            "left" | "right" | "up" | "down" | "pageup" | "pagedown" | "home" | "end" => {
                b.navigate(name, m.shift, m.control)
            }
            _ => return m.control || m.alt,
        }
        if let Some(d) = self.files.current_draft() {
            d.reveal();
        }
        cx.notify();
        true
    }

    pub(crate) fn buffer_line(
        &self,
        b: &Buffer,
        index: usize,
        active: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let span = &b.lines[index];

        let selected = b.selection();
        let parts = [
            span.start,
            selected.start.clamp(span.start, span.end),
            selected.end.clamp(span.start, span.end),
            span.end,
        ];
        let mut line = row()
            .h(px(b.line_height()))
            .font_family(crate::platform::CODE_FONT)
            .text_size(px(13.))
            .when(active, |el| el.bg(rgb(p.rail)))
            .child(
                text(
                    if b.notes {
                        String::new()
                    } else {
                        (index + 1).to_string()
                    },
                    11.,
                    if active { p.accent } else { p.muted },
                )
                .w(px(b.gutter()))
                .text_right()
                .pr(px(10.))
                .flex_none(),
            );
        let mut caret = false;
        for i in 0..parts.len() {
            let at = parts[i];
            if active && !caret && b.caret == at {
                caret = true;
                let focus = self.focus.clone();
                let entity = cx.entity();
                let view = entity.clone();
                line = line
                    .child(text(&self.preedit, 13., p.accent).flex_none())
                    .child(
                        canvas(
                            move |bounds, _, cx| view.update(cx, |ui, _| ui.cursor = Some(bounds)),
                            move |bounds, _, window, cx| {
                                window.handle_input(
                                    &focus,
                                    ElementInputHandler::new(bounds, entity),
                                    cx,
                                )
                            },
                        )
                        .w(px(1.5))
                        .h(px(17.))
                        .bg(rgb(p.accent))
                        .flex_none(),
                    );
            }
            if i + 1 < parts.len() && parts[i + 1] > at {
                let value = b.text[at..parts[i + 1]].replace('\t', "    ");
                let chunk = if b.memory && !b.notes && !selected.contains(&at) {
                    let raw = &b.text[span.clone()];
                    let offset = b.text[span.start..at].replace('\t', "    ").len();
                    code_text(&raw.replace('\t', "    "), offset, value)
                } else {
                    text(value, 13., p.text)
                };
                line = line.child(
                    chunk
                        .whitespace_nowrap()
                        .flex_none()
                        .when(selected.contains(&at), |el| {
                            el.bg(rgb(p.primary)).text_color(rgb(p.on_primary))
                        }),
                );
            }
        }
        line
    }

    fn text_line(&self, d: &Draft, index: usize, p: Theme, cx: &Context<Self>) -> Div {
        let active = self.files.focused && index == d.buffer.row() && !d.discard && !d.saving;
        let line = self.buffer_line(&d.buffer, index, active, p, cx);
        let width = f32::from(d.scroll.0.borrow().base_handle.bounds().size.width).max(80.);
        let item = line
            .id(("edit-file-line", index))
            .min_w(px(width))
            .pr(px(25.))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, window, cx| {
                    window.focus(&ui.focus, cx);
                    if !ui.files.focused {
                        ui.reset_input();
                        ui.files.focused = true;
                    }
                    ui.preedit.clear();
                    if let Some(d) = ui.files.draft_mut()
                        && index < d.buffer.lines.len()
                        && !d.discard
                        && !d.saving
                    {
                        let at = d.position(index, e.position.x.into());
                        d.buffer.jump(at, e.modifiers.shift);
                        if e.click_count >= 2 {
                            d.buffer.anchor = d.buffer.lines[index].start;
                            d.buffer.caret = d.buffer.lines[index].end;
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |ui, e: &MouseMoveEvent, _, cx| {
                if ui.files.focused
                    && e.pressed_button == Some(MouseButton::Left)
                    && let Some(d) = ui.files.draft_mut()
                    && index < d.buffer.lines.len()
                    && !d.discard
                    && !d.saving
                {
                    let at = d.position(index, e.position.x.into());
                    d.buffer.jump(at, true);
                    cx.notify();
                }
            }));
        row().h(px(21.)).child(item)
    }

    pub(super) fn text_editor_panel(&self, d: &Draft, p: Theme, cx: &Context<Self>) -> Div {
        let b = &d.buffer;
        let line = b.row();
        let col_no = b.text[b.lines[line].start..b.caret].chars().count() + 1;
        let eol = match b.newline {
            "\r\n" => "CRLF",
            "\r" => "CR",
            _ => "LF",
        };
        let status = format!(
            "{}UTF-8 · {eol}   {}:{}",
            if b.dirty() { "● " } else { "" },
            line + 1,
            col_no
        );
        let mut toolbar = row()
            .h(px(36.))
            .px(px(9.))
            .gap(px(5.))
            .bg(rgb(p.rail))
            .flex_none();
        if d.discard {
            toolbar = toolbar
                .child(text(self.t("放弃修改？", "Discard edits?"), 12., p.red).flex_1())
                .child(
                    p.button("keep-text", self.t("继续", "Keep"))
                        .h(px(27.))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if let Some(d) = ui.files.draft_mut() {
                                d.discard = false;
                            }
                            cx.notify();
                        })),
                )
                .child(
                    p.button("discard-text", self.t("放弃", "Discard"))
                        .h(px(27.))
                        .on_click(cx.listener(|ui, _, _, cx| ui.cancel_file_text(true, cx))),
                );
        } else if d.saving {
            toolbar = toolbar.child(text(self.t("正在保存…", "Saving…"), 12., p.sub));
        } else {
            toolbar = toolbar
                .child(text(status, 11., p.sub).flex_1().min_w_0().truncate())
                .child(
                    p.icon_button("copy-draft", COPY)
                        .tooltip(p.tip(self.t("复制全文", "Copy all")))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if let Some(d) = ui.files.current_draft() {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    d.buffer.text.clone(),
                                ));
                            }
                            ui.show(ui.t("已复制全文", "Copied text"), cx);
                        })),
                )
                .child(
                    p.icon_button("cancel-draft", CROSS)
                        .tooltip(p.tip(self.t("取消编辑  Esc", "Cancel  Esc")))
                        .on_click(cx.listener(|ui, _, _, cx| ui.cancel_file_text(false, cx))),
                )
                .child(
                    p.primary("save-draft")
                        .h(px(27.))
                        .px(px(10.))
                        .text_size(px(12.))
                        .child(icon(CHECK, 13., p.on_primary))
                        .child(self.t("保存", "Save"))
                        .tooltip(p.tip(if cfg!(target_os = "macos") {
                            "Cmd+S"
                        } else {
                            "Ctrl+S"
                        }))
                        .on_click(cx.listener(|ui, _, _, cx| ui.save_file_text(cx))),
                );
        }
        col()
            .flex_1()
            .min_h_0()
            .child(toolbar)
            .when_some(d.error, |el, e| {
                el.child(text(e.message(self), 12., p.red).p(px(8.)).flex_none())
            })
            .child(
                uniform_list(
                    "edit-file-text-list",
                    b.lines.len(),
                    cx.processor(move |ui, range: Range<usize>, _, cx| {
                        let Some(current) = ui.files.current_draft() else {
                            return Vec::new();
                        };
                        range
                            .filter(|&i| i < current.buffer.lines.len())
                            .map(|i| ui.text_line(current, i, p, cx))
                            .collect()
                    }),
                )
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .with_width_from_item(Some(b.widest))
                .track_scroll(&d.scroll)
                .flex_1()
                .min_h_0(),
            )
            .child(
                text(
                    if cfg!(target_os = "macos") {
                        self.t("Cmd+S 保存 · 返回保留草稿", "Cmd+S Save · Back keeps draft")
                    } else {
                        self.t(
                            "Ctrl+S 保存 · 返回保留草稿",
                            "Ctrl+S Save · Back keeps draft",
                        )
                    },
                    11.,
                    p.muted,
                )
                .px(px(9.))
                .py(px(5.))
                .flex_none(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_buffers_survive_blur_and_reload_without_cross_project_access() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a"), "original").unwrap();
        let key = Key {
            project: 5,
            root: dir.path().to_owned(),
            path: "a".into(),
        };
        let source = read_text(&key.root, &key.path).unwrap().source;
        let mut draft = Draft {
            buffer: Buffer::new(source),
            error: None,
            discard: false,
            saving: false,
            scroll: Default::default(),
        };
        draft.buffer.edit("unsaved").unwrap();
        let mut files = Files::default();
        files.reset(Some(5));
        files.drafts.insert(key.clone(), draft);
        files.active_draft = Some(key.clone());
        files.blur();
        assert!(files.has_unsaved(None));
        assert!(files.unsaved_below(&key.path));
        files.reset(Some(6));
        assert!(files.current_draft().is_none());
        assert!(!files.has_unsaved(Some(6)));
        assert!(!files.unsaved_below(&key.path));
        files.discard_project(6);
        assert_eq!(files.drafts[&key].buffer.text, "unsavedoriginal");
        files.discard_project(5);
        assert!(!files.has_unsaved(None));
        assert_eq!(
            fs::read_to_string(key.root.join(&key.path)).unwrap(),
            "original"
        );
    }
}
