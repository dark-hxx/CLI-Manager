use super::text_buffer::{Buffer, columns};
use super::*;
use gpui::{ElementInputHandler, Keystroke, ScrollStrategy, canvas, point};

#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Key {
    pub(super) project: u64,
    pub(super) root: PathBuf,
    pub(super) path: PathBuf,
}

pub(super) struct Draft {
    pub(super) layout: layout::Layout,
    pub(super) preferred_column: Option<usize>,
    pub(super) restore_top: Option<usize>,
    pub(super) search: search::Search,
    pub(super) buffer: Buffer,
    pub(super) error: Option<Issue>,
    pub(super) saving: bool,
    pub(super) scroll: UniformListScrollHandle,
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
        line: Range<usize>,
        x: f32,
    ) -> usize {
        let handle = scroll.0.borrow().base_handle.clone();
        let local =
            x - f32::from(handle.bounds().origin.x) - f32::from(handle.offset().x) - self.gutter();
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
        self.drafts
            .iter()
            .any(|(key, d)| project.is_none_or(|id| key.project == id) && (d.saving() || d.dirty()))
    }
    pub(crate) fn discard_project(&mut self, id: u64) {
        self.drafts.retain(|key, _| key.project != id);
        if self.active_draft.as_ref().is_some_and(|k| k.project == id) {
            self.leave_pane();
        }
    }
    pub(super) fn unsaved_below(&self, path: &Path) -> bool {
        self.drafts.iter().any(|(key, d)| {
            self.owns(key.project, &key.root)
                && key.path.starts_with(path)
                && (d.saving() || d.dirty())
        })
    }
    pub(super) fn current_draft(&self) -> Option<&Draft> {
        self.drafts.get(self.active_draft.as_ref()?)?.draft()
    }
    pub(super) fn draft_mut(&mut self) -> Option<&mut Draft> {
        self.drafts
            .get_mut(self.active_draft.as_ref()?)?
            .draft_mut()
    }
}

impl Workspace {
    pub(super) fn file_in_use(&self, path: &Path) -> bool {
        let Some((_, root)) = self.work_scope() else {
            return true;
        };
        let target = root.join(path);
        self.files.drafts.iter().any(|(key, d)| {
            (d.saving() || d.dirty()) && key.root.join(&key.path).starts_with(&target)
        })
    }
    pub(super) fn text_file_key(&self, path: &Path) -> Option<Key> {
        let (project, root) = self.work_scope()?;
        Some(Key {
            project,
            root,
            path: path.to_owned(),
        })
    }

    pub(super) fn insert_file_text(&mut self, value: &str) {
        if self.files.active_diff.is_some() || self.files.preview.is_some() {
            return;
        }
        if let Some(d) = self.files.draft_mut()
            && !d.saving
        {
            if d.search.insert(&mut d.buffer, value) {
                d.reveal();
                return;
            }
            d.preferred_column = None;
            d.error = d.buffer.edit(value).err();
            d.reveal();
        }
    }

    pub(super) fn save_file_text(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.files.active_draft.clone() else {
            return;
        };
        if self.text_file_key(&key.path).as_ref() != Some(&key) || !self.preedit.is_empty() {
            return;
        }
        let Some(d) = self.files.draft_mut() else {
            return;
        };
        if d.saving || !d.buffer.dirty() {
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
                let visible = ui.file_pane_visible()
                    && ui.files.active_draft.as_ref() == Some(&key)
                    && ui.text_file_key(&key.path).as_ref() == Some(&key);
                let Some(document) = ui.files.drafts.get_mut(&key) else {
                    return;
                };
                let Some(d) = document.draft_mut().filter(|d| d.saving) else {
                    return;
                };
                d.saving = false;
                match result {
                    Err(issue) => {
                        d.error = Some(issue);
                        if !visible {
                            ui.show(issue.message(ui), cx);
                        }
                    }
                    Ok(saved) => {
                        let stamp = saved.stamp;
                        d.buffer.original = saved;
                        document.stamp = Some(stamp);
                        if ui.text_file_key(&key.path).as_ref() == Some(&key) {
                            ui.refresh_local_git(cx);
                        }
                        if visible {
                            ui.show(ui.t("文件已保存", "File saved"), cx);
                        }
                    }
                }
                ui.files.reclaim_documents();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn file_text_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if let Some(diff) = self.files.active_diff.clone() {
            if key.modifiers.control {
                match key.key.as_str() {
                    "w" if !key.modifiers.shift => self.close_git_diff(&diff, cx),
                    "tab" => self.cycle(key.modifiers.shift, cx),
                    _ => return true,
                }
            }
            return true;
        }
        if self.files.preview.is_some() || self.files.current_draft().is_none() {
            return self.preview_key(key, cx);
        }
        if key.modifiers.control && matches!(key.key.as_str(), "=" | "+" | "-" | "0") {
            self.zoom_document(
                match key.key.as_str() {
                    "0" => 0,
                    "-" => -1,
                    _ => 1,
                },
                cx,
            );
            return true;
        }
        if let Some(consumed) = self.document_search_key(key, cx) {
            return consumed;
        }
        let name = key.key.as_str();
        let m = key.modifiers;
        if name == "f" && m.alt && !m.control && !m.shift && self.in_files() {
            self.begin_file_action(Action::Search, cx);
            return true;
        }
        let Some(d) = self.files.draft_mut() else {
            return false;
        };
        if d.saving {
            return true;
        }
        if matches!(name, "up" | "down" | "pageup" | "pagedown") {
            d.vertical(name, m.shift);
            d.reveal();
            cx.notify();
            return true;
        }
        d.preferred_column = None;
        let b = &mut d.buffer;
        match name {
            "w" if m.control && !m.shift => {
                if let Some(key) = self.files.active_draft.clone() {
                    self.request_close_documents(vec![key], cx)
                }
            }
            "escape" => b.anchor = b.caret,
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
            "enter" => d.error = b.newline_with_indent().err(),
            "tab" if m.control => self.cycle(m.shift, cx),
            "tab" => d.error = b.indent_rows(m.shift).err(),
            "backspace" | "delete" => {
                if b.selection().is_empty() {
                    b.horizontal(name == "backspace", true, m.control);
                }
                d.error = b.edit("").err();
            }
            "left" | "right" => b.horizontal(name == "left", m.shift, m.control),
            "home" | "end" => b.navigate(name, m.shift, m.control),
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
        (index, span): (usize, Range<usize>),
        active: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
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
                    if b.notes || b.lines[index].start != span.start {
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
                    // 折行仍按源行着色，避免注释或字符串在续行变色；超长行限于当前片段。
                    let line = &b.lines[index];
                    let source = if line.len() <= 16 * 1024 { line } else { &span };
                    let raw = &b.text[source.clone()];
                    let offset = b.text[source.start..at].replace('\t', "    ").len();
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
            "{}{} · {eol}   {}:{}",
            if b.dirty() { "● " } else { "" },
            b.original.codec.name(),
            line + 1,
            col_no
        );
        col()
            .flex_1()
            .min_h_0()
            .when_some(d.error, |el, e| {
                el.child(text(e.message(self), 12., p.red).p(px(8.)).flex_none())
            })
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(
                        uniform_list(
                            "edit-file-text-list",
                            d.layout.rows.len(),
                            cx.processor(move |ui, range: Range<usize>, window, cx| {
                                let Some(current) = ui.files.current_draft() else {
                                    return Vec::new();
                                };
                                range
                                    .filter(|&i| i < current.layout.rows.len())
                                    .map(|i| ui.text_line(current, i, p, window, cx))
                                    .collect()
                            }),
                        )
                        .track_scroll(&d.scroll)
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .min_h_0(),
                    )
                    .child(self.overview(d, p, cx)),
            )
            .child(
                row()
                    .flex_none()
                    .h(px(23.))
                    .justify_end()
                    .px(px(10.))
                    .bg(rgb(p.rail))
                    .gap(px(5.))
                    .child(
                        p.icon_button("document-search", crate::style::SEARCH)
                            .size(px(20.))
                            .tooltip(p.tip(self.t("查找与替换", "Find and replace")))
                            .on_click(
                                cx.listener(|ui, _, _, cx| ui.open_document_search(false, cx)),
                            ),
                    )
                    .children(
                        [
                            (-1, "−".to_owned()),
                            (0, format!("{} px", d.layout.size)),
                            (1, "+".to_owned()),
                        ]
                        .map(|(step, label)| {
                            row()
                                .id(("document-zoom", (step + 1) as usize))
                                .px(px(5.))
                                .cursor_pointer()
                                .rounded_sm()
                                .hover(move |s| s.bg(rgb(p.hover)))
                                .child(text(label, 11., p.sub))
                                .tooltip(p.tip(match step {
                                    -1 => self.t("缩小", "Zoom out"),
                                    0 => self.t("恢复字号", "Reset font size"),
                                    _ => self.t("放大", "Zoom in"),
                                }))
                                .on_click(
                                    cx.listener(move |ui, _, _, cx| ui.zoom_document(step, cx)),
                                )
                        }),
                    )
                    .child(text(status, 11., p.muted)),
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
        let source = read_text(&key.root, &key.path).unwrap();
        let mut document = pane::Document::text(1, Buffer::new(source));
        let draft = document.draft_mut().unwrap();
        draft.buffer.edit("unsaved").unwrap();
        let mut files = Files::default();
        files.reset(Some((5, key.root.clone())));
        files.drafts.insert(key.clone(), document);
        files.active_draft = Some(key.clone());
        files.blur();
        assert!(files.has_unsaved(None));
        assert!(files.unsaved_below(&key.path));
        files.reset(Some((6, key.root.clone())));
        assert!(files.current_draft().is_none());
        assert!(!files.has_unsaved(Some(6)));
        assert!(!files.unsaved_below(&key.path));
        files.discard_project(6);
        assert_eq!(
            files.drafts[&key].draft().unwrap().buffer.text,
            "unsavedoriginal"
        );
        files.discard_project(5);
        assert!(!files.has_unsaved(None));
        assert_eq!(
            fs::read_to_string(key.root.join(&key.path)).unwrap(),
            "original"
        );
    }
}
