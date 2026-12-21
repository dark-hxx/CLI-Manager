//! File tabs share the centre of the desk, not the terminal PTY or tree focus.
use super::{
    editor::{Draft, Key},
    text_buffer::Buffer,
    *,
};
use crate::style::{CODE, CROSS};
use gpui::{MouseButton, MouseDownEvent};

impl Files {
    pub(crate) fn leave_pane(&mut self) {
        self.open_serial += 1;
        self.loading_document = false;
        self.active_draft = None;
        self.typing = false;
    }

    // A successful local move invalidates the old identity. Keep unsaved buffers
    // even if input arrived while the operation was running.
    pub(super) fn remove_clean_paths(&mut self, root: &Path, paths: &[PathBuf]) {
        self.drafts.retain(|key, d| {
            d.saving
                || d.buffer.dirty()
                || !paths
                    .iter()
                    .any(|path| key.root.join(&key.path).starts_with(root.join(path)))
        });
        if self
            .active_draft
            .as_ref()
            .is_some_and(|k| !self.drafts.contains_key(k))
        {
            self.leave_pane();
        }
    }

    pub(super) fn follow_rename(&mut self, root: &Path, from: &Path, to: &Path) {
        let keys = self
            .drafts
            .keys()
            .filter(|k| k.root == root && k.path.starts_with(from))
            .cloned()
            .collect::<Vec<_>>();
        for old in keys {
            let Ok(suffix) = old.path.strip_prefix(from) else {
                continue;
            };
            let mut path = to.to_owned();
            if !suffix.as_os_str().is_empty() {
                path.push(suffix);
            }
            let next = Key {
                path,
                ..old.clone()
            };
            if self.drafts.contains_key(&next) {
                continue;
            }
            if let Some(d) = self.drafts.remove(&old) {
                if self.active_draft.as_ref() == Some(&old) {
                    self.active_draft = Some(next.clone());
                }
                self.drafts.insert(next, d);
            }
        }
    }

    fn keys_for(&self, project: u64, root: &Path) -> Vec<Key> {
        let mut tabs = self
            .drafts
            .iter()
            .filter(|(k, _)| k.project == project && k.root == root)
            .collect::<Vec<_>>();
        tabs.sort_by_key(|(_, draft)| draft.opened);
        tabs.into_iter().map(|(k, _)| k.clone()).collect()
    }
}

impl Workspace {
    pub(crate) fn file_pane_visible(&self) -> bool {
        self.page == crate::workspace::Page::Desk
            && self.files.active_draft.as_ref().is_some_and(|k| {
                Some(k.project) == self.project_id()
                    && Some(k.root.as_path()) == self.project_dir()
                    && self.files.drafts.contains_key(k)
            })
    }

    pub(super) fn file_keys(&self) -> Vec<Key> {
        self.project()
            .map_or_else(Vec::new, |p| self.files.keys_for(p.id, &p.path))
    }

    pub(crate) fn has_file_tabs(&self) -> bool {
        self.files.drafts.keys().any(|k| {
            Some(k.project) == self.project_id() && Some(k.root.as_path()) == self.project_dir()
        })
    }

    pub(super) fn activate_file(&mut self, key: Key, cx: &mut Context<Self>) {
        if self.text_file_key(&key.path).as_ref() != Some(&key)
            || !self.files.drafts.contains_key(&key)
        {
            return;
        }
        self.reset_input();
        if let Some(d) = self.files.drafts.get_mut(&key) {
            d.visited = self.files.open_serial;
        }
        if self.in_files() {
            self.files.selected = Some(key.path.clone());
            self.files.marked.clear();
        }
        if let Some(index) = self.file_keys().iter().position(|k| k == &key) {
            self.files.tab_scroll.scroll_to_item(index);
        }
        self.tab_scroll
            .scroll_to_item(self.tabs.iter().filter(|tab| !tab.parked).count());
        self.files.active_draft = Some(key);
        self.files.typing = true;
        cx.notify();
    }

    pub(crate) fn open_document(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(key) = self.text_file_key(&path) else {
            return;
        };
        if self.files.drafts.contains_key(&key) {
            self.activate_file(key, cx);
            return;
        }
        if self.files.drafts.len() >= 12 {
            self.show(
                self.t(
                    "请先关闭其他文件（最多 12 个）",
                    "Close another file first (limit: 12)",
                ),
                cx,
            );
            return;
        }
        self.reset_input();
        self.files.loading_document = true;
        let serial = self.files.open_serial;
        let task = cx.background_spawn(async move {
            let result = read_text(&key.root, &key.path).map(Buffer::new);
            (key, result)
        });
        cx.spawn(async move |this, cx| {
            let (key, result) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if ui.files.open_serial != serial {
                    return;
                }
                ui.files.loading_document = false;
                if ui.text_file_key(&key.path).as_ref() != Some(&key)
                    || ui.page != crate::workspace::Page::Desk
                    || ui.confirm.is_some()
                {
                    return;
                }
                match result {
                    Ok(buffer) => {
                        ui.files.drafts.insert(
                            key.clone(),
                            Draft {
                                search: Default::default(),
                                layout: Default::default(),
                                preferred_column: None,
                                opened: serial,
                                buffer,
                                error: None,
                                visited: serial,
                                saving: false,
                                scroll: Default::default(),
                            },
                        );
                        ui.activate_file(key, cx);
                    }
                    Err(issue) => ui.show(issue.message(ui), cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn last_document(&self) -> Option<Key> {
        self.file_keys()
            .into_iter()
            .max_by_key(|key| self.files.drafts[key].visited)
    }

    pub(crate) fn resume_file_pane(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.last_document() {
            self.activate_file(key, cx);
        }
    }

    pub(crate) fn file_session_tab(&self, p: Theme, cx: &Context<Self>) -> Option<Div> {
        if !self.has_file_tabs() {
            return None;
        }
        let active = self.file_pane_visible();
        let label = self.t("文件编辑器", "File editor");
        let dirty = self.files.has_unsaved(self.project_id());
        let tab = row()
            .id("editor-session")
            .h(px(29.))
            .rounded_md()
            .gap(px(6.))
            .px(px(10.))
            .cursor_pointer()
            .bg(rgb(if active { p.active } else { p.panel }))
            .hover(move |s| s.bg(rgb(p.hover)))
            .child(icon(CODE, 14., p.accent))
            .child(text(label, 12., if active { p.text } else { p.sub }))
            .when(dirty, |tab| tab.child(crate::style::dot(p.accent)))
            .on_click(cx.listener(move |ui, _, window, cx| {
                window.focus(&ui.focus, cx);
                ui.resume_file_pane(cx);
            }));
        Some(row().flex_none().child(tab))
    }

    pub(crate) fn file_pane(&self, p: Theme, cx: &Context<Self>) -> Option<Div> {
        if !self.file_pane_visible() {
            return None;
        }
        let draft = self.files.current_draft()?;
        let key = self.files.active_draft.as_ref()?;
        let tabs = row()
            .id("document-tabs")
            .w_full()
            .h(px(32.))
            .flex_none()
            .bg(rgb(p.rail))
            .border_b_1()
            .border_color(rgb(p.line))
            .overflow_x_scroll()
            .track_scroll(&self.files.tab_scroll)
            .children(self.file_keys().into_iter().map(|k| {
                let active = &k == key;
                let name = k
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let dirty = self.files.drafts[&k].buffer.dirty();
                let close = k.clone();
                let middle = k.clone();
                let menu = k.clone();
                row()
                    .id(format!("document:{}", k.path.display()))
                    .h(px(28.))
                    .rounded_t_md()
                    .flex_none()
                    .max_w(px(180.))
                    .gap(px(6.))
                    .px(px(9.))
                    .cursor_pointer()
                    .border_r_1()
                    .border_color(rgb(p.line))
                    .when(active, |el| {
                        el.bg(rgb(p.bg)).border_t_2().border_color(rgb(p.accent))
                    })
                    .when(!active, |el| el.hover(move |s| s.bg(rgb(p.hover))))
                    .child(crate::artwork::file(&name, 15.))
                    .child(
                        text(
                            if dirty { format!("{name} *") } else { name },
                            12.,
                            if active { p.text } else { p.sub },
                        )
                        .min_w_0()
                        .truncate()
                        .id("filename")
                        .when(self.menu.is_none(), |label| {
                            label.tooltip(p.tip(k.path.display().to_string()))
                        }),
                    )
                    .child(
                        p.icon_button("close-document", CROSS)
                            .size(px(18.))
                            .when(self.menu.is_none(), |b| {
                                b.tooltip(p.tip(self.t("关闭文件", "Close file")))
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.request_close_documents(vec![close.clone()], cx);
                            })),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            ui.document_popup(menu.clone(), e.position, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |ui, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            ui.request_close_documents(vec![middle.clone()], cx);
                        }),
                    )
                    .on_click(cx.listener(move |ui, _, window, cx| {
                        window.focus(&ui.focus, cx);
                        ui.activate_file(k.clone(), cx);
                    }))
            }));
        Some(
            col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .bg(rgb(p.bg))
                .child(self.document_header(key, draft, p, cx))
                .child(tabs)
                .children(self.search_strip(draft, p, cx))
                .child(self.text_editor_panel(draft, p, cx)),
        )
    }

    fn document_header(&self, key: &Key, draft: &Draft, p: Theme, cx: &Context<Self>) -> Div {
        let mut title = key
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if draft.buffer.dirty() {
            title.push_str(" *");
        }
        let enabled = draft.buffer.dirty() && !draft.saving;
        row()
            .h(px(40.))
            .px(px(10.))
            .gap(px(6.))
            .flex_none()
            .bg(rgb(p.panel))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(icon(CODE, 15., p.sub))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        text(title, 12., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                    .child(text(key.path.display().to_string(), 10., p.muted).truncate()),
            )
            .children([false, true].map(|context| {
                let (id, label) = if context {
                    ("copy-file-context", self.t("AI 上下文", "AI context"))
                } else {
                    ("copy-file-anchor", self.t("AI 路径", "AI path"))
                };
                p.button(id, label)
                    .px(px(6.))
                    .h(px(26.))
                    .text_size(px(11.))
                    .flex_none()
                    .on_click(
                        cx.listener(move |ui, _, _, cx| ui.copy_document_reference(context, cx)),
                    )
            }))
            .child(
                p.button(
                    "save-draft",
                    if draft.saving {
                        self.t("保存中", "Saving")
                    } else {
                        self.t("保存", "Save")
                    },
                )
                .px(px(7.))
                .h(px(26.))
                .text_size(px(11.))
                .flex_none()
                .tooltip(p.tip(if cfg!(target_os = "macos") {
                    "Cmd+S"
                } else {
                    "Ctrl+S"
                }))
                .when(!enabled, |b| b.opacity(0.45).cursor_default())
                .when(enabled, |b| {
                    b.on_click(cx.listener(|ui, _, _, cx| ui.save_file_text(cx)))
                }),
            )
            .child(
                p.icon_button("close-editor", CROSS)
                    .size(px(22.))
                    .tooltip(p.tip(self.t("关闭文件编辑器", "Close file editor")))
                    .on_click(
                        cx.listener(|ui, _, _, cx| ui.request_close_documents(ui.file_keys(), cx)),
                    ),
            )
    }
    pub(crate) fn copy_document_reference(&mut self, context: bool, cx: &mut Context<Self>) {
        let (Some(key), Some(draft), Some(project)) = (
            &self.files.active_draft,
            self.files.current_draft(),
            self.project(),
        ) else {
            return;
        };
        let Some(path) = crate::input::ai_path(&key.path, false) else {
            return;
        };
        let value = reference(&project.name, &path, &draft.buffer, context);
        self.copy_file_text(
            Ok(value),
            if context {
                self.t("已复制 AI 上下文", "AI context copied")
            } else {
                self.t("已复制 AI 路径", "AI path copied")
            },
            cx,
        );
    }
}

fn reference(project: &str, relative: &str, b: &Buffer, context: bool) -> String {
    let path = format!(
        "@{project}/{}",
        relative.strip_prefix('@').unwrap_or(relative)
    );
    let mut value = if context {
        format!("path: {path}")
    } else {
        path
    };
    let range = b.selection();
    if !range.is_empty() {
        let first = b.lines.partition_point(|r| r.start <= range.start);
        let last = b.lines.partition_point(|r| r.start <= range.end);
        value.push_str(if context { "\nlines: " } else { " " });
        value.push_str(&format!("L{first}"));
        if last != first {
            value.push_str(&format!("-L{last}"));
        } else if !context {
            let selected = b.text[range].trim();
            if !selected.is_empty() {
                value.push(' ');
                value.push_str(selected);
            }
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_references_follow_selection_without_leaking_context_body() {
        let mut b = Buffer::document("中文\nbody");
        assert_eq!(reference("项目", "@src/a", &b, false), "@项目/src/a");
        b.jump("中文".len(), true);
        assert_eq!(
            reference("项目", "@src/a", &b, false),
            "@项目/src/a L1 中文"
        );
        assert_eq!(
            reference("项目", "@src/a", &b, true),
            "path: @项目/src/a\nlines: L1"
        );
        b.select_all();
        assert_eq!(
            reference("项目", "@src/a", &b, true),
            "path: @项目/src/a\nlines: L1-L2"
        );
    }

    #[test]
    fn refresh_and_rename_keep_editor_order_and_isolate_project_roots() {
        let mut files = Files::default();
        let root = Path::new("project");
        files.reset(Some(1));
        for (n, path) in ["src/z", "a"].into_iter().enumerate() {
            let key = Key {
                root: root.into(),
                project: 1,
                path: path.into(),
            };
            files.drafts.insert(
                key.clone(),
                Draft {
                    search: Default::default(),
                    layout: Default::default(),
                    preferred_column: None,
                    opened: n as u64,
                    visited: n as u64,
                    buffer: Buffer::document("input"),
                    error: None,
                    saving: false,
                    scroll: Default::default(),
                },
            );
            if n == 0 {
                files.active_draft = Some(key);
            }
        }
        files.typing = true;
        files.reset(Some(1));
        assert!(files.typing);
        assert!(files.keys_for(1, Path::new("other")).is_empty());
        files.follow_rename(root, Path::new("src"), Path::new("test"));
        let keys = files.keys_for(1, root);
        assert_eq!(files.active_draft.as_ref(), Some(&keys[0]));
        assert_eq!(keys[0].path, Path::new("test/z"));
        files
            .drafts
            .get_mut(&keys[0])
            .unwrap()
            .buffer
            .edit("draft")
            .unwrap();
        files.remove_clean_paths(root, &["test".into(), "a".into()]);
        assert_eq!(files.keys_for(1, root), keys[..1]);
        files.leave_pane();
        assert!(!files.typing);
        assert!(files.has_unsaved(Some(1)));
    }
}
