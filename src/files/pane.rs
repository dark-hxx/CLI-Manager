//! File tabs share the centre of the desk, not the terminal PTY or tree focus.
use super::{
    editor::{Draft, Key},
    residency::Position,
    sync::Stamp,
    text_buffer::Buffer,
    *,
};
use crate::style::{CODE, CROSS};
use gpui::{MouseButton, MouseDownEvent};

pub(super) struct Document {
    pub(super) opened: u64,
    pub(super) visited: u64,
    pub(super) stamp: Option<Stamp>,
    pub(super) body: Body,
}

pub(super) enum Body {
    Text(Box<Draft>),
    Image(picture::Picture),
    Dormant {
        source: Option<Box<text_buffer::Snapshot>>,
        position: Position,
    },
    Unsupported(Issue),
}

// Only the payload crosses the worker boundary; GPUI scroll state stays on the UI thread.
pub(super) enum Payload {
    Text(Box<Buffer>),
    Image(picture::Picture),
}

impl Payload {
    pub(super) fn load(key: &Key) -> Result<Self, Issue> {
        if picture::is_image(&key.path) {
            picture::load(&key.root, &key.path).map(Self::Image)
        } else {
            read_text(&key.root, &key.path)
                .map(|snapshot| Self::Text(Box::new(Buffer::new(snapshot))))
        }
    }
}

impl Document {
    fn new(opened: u64, body: Body) -> Self {
        Self {
            opened,
            visited: opened,
            stamp: None,
            body,
        }
    }
    pub(super) fn text(opened: u64, buffer: Buffer) -> Self {
        Self::new(
            opened,
            Body::Text(Box::new(Draft {
                search: Default::default(),
                layout: Default::default(),
                preferred_column: None,
                restore_top: None,
                buffer,
                error: None,
                saving: false,
                scroll: Default::default(),
            })),
        )
    }
    pub(super) fn from_payload(
        opened: u64,
        payload: Result<Payload, Issue>,
    ) -> Result<Self, Issue> {
        match payload {
            Ok(Payload::Text(buffer)) => Ok(Self::text(opened, *buffer)),
            Ok(Payload::Image(image)) => Ok(Self::new(opened, Body::Image(image))),
            Err(
                issue @ (Issue::Unsupported | Issue::Large | Issue::LongLine | Issue::ImageLarge),
            ) => Ok(Self::new(opened, Body::Unsupported(issue))),
            Err(issue) => Err(issue),
        }
    }

    pub(super) fn refresh(&mut self, payload: Result<Payload, Issue>) -> Result<(), Issue> {
        if self.saving() || self.dirty() {
            return Err(Issue::Unsaved);
        }
        let mut next = Self::from_payload(self.opened, payload)?;
        if let Some(d) = next.draft_mut() {
            match &mut self.body {
                Body::Text(old) if old.buffer.text == d.buffer.text => {
                    // A touch or the echo of our own save must not erase undo history.
                    std::mem::swap(&mut old.buffer.original, &mut d.buffer.original);
                    return Ok(());
                }
                Body::Text(old) => {
                    Position::of(old).restore(d);
                    d.buffer.revision = old.buffer.revision + 1;
                    d.search = std::mem::take(&mut old.search);
                }
                Body::Dormant { position, .. } => position.restore(d),
                _ => {}
            }
        }
        self.body = next.body;
        Ok(())
    }
    pub(super) fn draft(&self) -> Option<&Draft> {
        match &self.body {
            Body::Text(d) => Some(d),
            _ => None,
        }
    }
    pub(super) fn draft_mut(&mut self) -> Option<&mut Draft> {
        match &mut self.body {
            Body::Text(d) => Some(d),
            _ => None,
        }
    }
    pub(super) fn dirty(&self) -> bool {
        self.draft().is_some_and(|d| d.buffer.dirty())
    }
    pub(super) fn saving(&self) -> bool {
        self.draft().is_some_and(|d| d.saving)
    }
}

impl Files {
    pub(crate) fn leave_pane(&mut self) {
        self.open_serial += 1;
        self.loading_document = false;
        self.preview = None;
        self.typing = false;
        self.active_diff = None;
        if self.active_draft.take().is_some() {
            self.reclaim_documents();
        }
    }

    // A successful local move invalidates the old identity. Keep unsaved buffers
    // even if input arrived while the operation was running.
    pub(super) fn remove_clean_paths(&mut self, root: &Path, paths: &[PathBuf]) {
        self.drafts.retain(|key, d| {
            d.saving()
                || d.dirty()
                || !key
                    .root
                    .join(&key.path)
                    .strip_prefix(root)
                    .is_ok_and(|relative| paths.iter().any(|path| relative.starts_with(path)))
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
                    self.preview = None;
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
        if self.page != crate::workspace::Page::Desk {
            return false;
        }
        if self.files.active_diff.as_ref().is_some_and(|key| {
            Some(key.project) == self.project_id()
                && Some(key.root.as_path()) == self.project_dir()
                && self.files.diff_tabs.contains_key(key)
        }) {
            return true;
        }
        self.files.active_draft.as_ref().is_some_and(|k| {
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
        }) || self.files.diff_tabs.keys().any(|k| {
            Some(k.project) == self.project_id() && Some(k.root.as_path()) == self.project_dir()
        })
    }

    pub(super) fn activate_file(&mut self, key: Key, cx: &mut Context<Self>) {
        if self.text_file_key(&key.path).as_ref() != Some(&key)
            || !self.files.drafts.contains_key(&key)
        {
            return;
        }
        self.files.active_diff = None;
        self.open_target(key.path, None, cx);
    }

    fn focus_document(&mut self, key: Key, cx: &mut Context<Self>) {
        self.reset_input();
        self.files.open_serial = self.files.open_serial.wrapping_add(1);
        self.files.loading_document = false;
        self.files.active_diff = None;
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
        if self.files.active_draft.as_ref() != Some(&key) {
            self.files.preview = None;
        }
        self.files.active_draft = Some(key);
        self.reveal_focused_tab();
        self.files.typing = true;
        self.files.reclaim_documents();
        cx.notify();
    }

    pub(crate) fn open_document(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_target(path, None, cx)
    }

    pub(super) fn open_target(
        &mut self,
        path: PathBuf,
        target: Option<markdown::Destination>,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.text_file_key(&path) else {
            return;
        };
        let existing = self.files.drafts.get(&key).map(|doc| doc.opened);
        let cached = if existing.is_some() {
            self.focus_document(key.clone(), cx);
            let doc = &self.files.drafts[&key];
            let Body::Dormant { source, .. } = &doc.body else {
                self.apply_destination(target, cx);
                return;
            };
            source.as_deref().cloned().zip(doc.stamp)
        } else {
            self.reset_input();
            self.files.open_serial = self.files.open_serial.wrapping_add(1);
            self.files.active_diff = None;
            None
        };
        self.files.loading_document = true;
        let serial = self.files.open_serial;
        let task = cx.background_spawn(async move {
            let probe = (cached.is_some() || picture::is_image(&key.path))
                .then(|| Stamp::observe(&key).ok())
                .flatten();
            let result = match cached {
                Some((source, old)) if Some(old) == probe => {
                    Ok(Payload::Text(Box::new(Buffer::new(source))))
                }
                _ => Payload::load(&key),
            };
            let stamp = match &result {
                Ok(Payload::Text(buffer)) => Some(buffer.original.stamp),
                _ => probe.or_else(|| Stamp::observe(&key).ok()),
            };
            (key, stamp, result)
        });
        cx.spawn(async move |this, cx| {
            let (key, stamp, result) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if ui.files.open_serial != serial {
                    return;
                }
                ui.files.loading_document = false;
                cx.notify();
                if ui.text_file_key(&key.path).as_ref() != Some(&key)
                    || ui.page != crate::workspace::Page::Desk
                    || ui.confirm.is_some()
                {
                    return;
                }
                let outcome = match (existing, ui.files.drafts.get_mut(&key)) {
                    (Some(id), Some(doc))
                        if id == doc.opened && matches!(doc.body, Body::Dormant { .. }) =>
                    {
                        doc.refresh(result).map(|()| doc.stamp = stamp)
                    }
                    (None, None) => Document::from_payload(serial, result).map(|mut doc| {
                        doc.stamp = stamp;
                        ui.files.drafts.insert(key.clone(), doc);
                    }),
                    _ => return, // Closed, renamed or reopened while the worker was reading.
                };
                if let Err(issue) = outcome {
                    ui.show(issue.message(ui), cx);
                    return;
                }
                ui.focus_document(key, cx);
                ui.apply_destination(target, cx);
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
        let document = self.last_document();
        let diff = self
            .files
            .diff_tabs
            .values()
            .filter(|tab| {
                Some(tab.key.project) == self.project_id()
                    && Some(tab.key.root.as_path()) == self.project_dir()
            })
            .max_by_key(|tab| tab.visited);
        if let Some(diff) = diff
            && document
                .as_ref()
                .is_none_or(|key| diff.visited > self.files.drafts[key].visited)
        {
            self.activate_diff(diff.key.clone(), cx);
        } else if let Some(key) = document {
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
        let close = p
            .icon_button("close-editor-session", CROSS)
            .size(px(18.))
            .tooltip(p.tip(self.t("关闭文件编辑器", "Close file editor")))
            .on_click(cx.listener(|ui, _, _, cx| {
                cx.stop_propagation();
                ui.request_close_file_session(cx);
            }));
        let tab = row()
            .id("editor-session")
            .h(px(29.))
            .rounded_md()
            .gap(px(6.))
            .px(px(8.))
            .cursor_pointer()
            .bg(rgb(if active { p.active } else { p.panel }))
            .hover(move |s| s.bg(rgb(p.hover)))
            .child(icon(CODE, 14., p.accent))
            .child(text(label, 12., if active { p.text } else { p.sub }))
            .when(dirty, |tab| tab.child(crate::style::dot(p.accent)))
            .child(close)
            .on_click(cx.listener(move |ui, _, window, cx| {
                window.focus(&ui.focus, cx);
                ui.resume_file_pane(cx);
            }));
        Some(row().flex_none().child(tab))
    }

    pub(super) fn document_tabs(&self, p: Theme, cx: &Context<Self>) -> gpui::Stateful<Div> {
        row()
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
                let active = self.files.active_draft.as_ref() == Some(&k);
                let name = k
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let dirty = self.files.drafts[&k].dirty();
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
            }))
            .children(
                self.files
                    .diff_tabs
                    .values()
                    .filter(|tab| {
                        Some(tab.key.project) == self.project_id()
                            && Some(tab.key.root.as_path()) == self.project_dir()
                    })
                    .map(|tab| {
                        let k = tab.key.clone();
                        let close = k.clone();
                        let middle = k.clone();
                        let active = self.files.active_diff.as_ref() == Some(&k);
                        let group = match k.group {
                            super::DiffGroup::Staged => self.t("已暂存", "Staged"),
                            super::DiffGroup::Working => self.t("未暂存", "Unstaged"),
                        };
                        let name = format!(
                            "{} · {}",
                            k.path.file_name().unwrap_or_default().to_string_lossy(),
                            group
                        );
                        row()
                            .id(format!("diff:{:?}:{}", k.group, k.path.display()))
                            .h(px(28.))
                            .rounded_t_md()
                            .flex_none()
                            .max_w(px(240.))
                            .gap(px(6.))
                            .px(px(9.))
                            .cursor_pointer()
                            .border_r_1()
                            .border_color(rgb(p.line))
                            .when(active, |el| {
                                el.bg(rgb(p.bg)).border_t_2().border_color(rgb(p.accent))
                            })
                            .when(!active, |el| el.hover(move |s| s.bg(rgb(p.hover))))
                            .child(icon(CODE, 14., p.blue))
                            .child(
                                text(name, 12., if active { p.text } else { p.sub })
                                    .min_w_0()
                                    .truncate(),
                            )
                            .child(
                                p.icon_button("close-diff", CROSS)
                                    .size(px(18.))
                                    .tooltip(p.tip(self.t("关闭差异", "Close diff")))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        cx.stop_propagation();
                                        ui.close_git_diff(&close, cx);
                                    })),
                            )
                            .on_mouse_down(
                                MouseButton::Middle,
                                cx.listener(move |ui, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    ui.close_git_diff(&middle, cx);
                                }),
                            )
                            .on_click(cx.listener(move |ui, _, window, cx| {
                                window.focus(&ui.focus, cx);
                                ui.activate_diff(k.clone(), cx);
                            }))
                    }),
            )
    }

    pub(crate) fn file_pane(&self, cx: &Context<Self>) -> Option<Div> {
        if !self.file_pane_visible() {
            return None;
        }
        let p = self.document_theme();
        if let Some(key) = self.files.active_diff.as_ref()
            && let Some(tab) = self.files.diff_tabs.get(key)
        {
            return Some(self.diff_tab_pane(tab, p, cx));
        }
        let key = self.files.active_draft.as_ref()?;
        let draft = self.files.drafts.get(key)?;
        Some(
            col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .bg(rgb(p.bg))
                .child(self.document_header(key, draft, p, cx))
                .child(self.document_tabs(p, cx))
                .child(match &draft.body {
                    Body::Image(picture) => picture.panel(p),
                    Body::Dormant { .. } => {
                        col().flex_1().items_center().justify_center().child(text(
                            if self.files.loading_document {
                                self.t("正在读取…", "Loading…")
                            } else {
                                self.t(
                                    "文件尚未载入，点击标签重试",
                                    "File not loaded. Click the tab to retry.",
                                )
                            },
                            13.,
                            p.sub,
                        ))
                    }
                    Body::Unsupported(issue) => col()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .child(icon(CODE, 32., p.muted))
                        .child(text(issue.message(self), 13., p.sub)),
                    Body::Text(d) => {
                        if let Some(preview) = &self.files.preview {
                            self.markdown_panel(preview, d, p, cx)
                        } else {
                            col()
                                .flex_1()
                                .min_h_0()
                                .children(self.search_strip(d, p, cx))
                                .child(self.text_editor_panel(d, p, cx))
                        }
                    }
                }),
        )
    }

    fn document_header(&self, key: &Key, draft: &Document, p: Theme, cx: &Context<Self>) -> Div {
        let mut title = key
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if draft.dirty() {
            title.push_str(" *");
        }
        let enabled = draft.dirty() && !draft.saving();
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
            .when(
                draft.draft().is_some() && markdown::supported(&key.path),
                |el| el.child(self.markdown_modes(p, cx)),
            )
            .when_some(external_open_label(&key.path), |el, (zh, en)| {
                let path = key.path.clone();
                let root = key.root.clone();
                el.child(
                    p.button("open-file-external", self.t(zh, en))
                        .px(px(6.))
                        .h(px(26.))
                        .text_size(px(11.))
                        .flex_none()
                        .when(draft.dirty() || draft.saving(), |button| {
                            button.opacity(0.45).cursor_default()
                        })
                        .when(!draft.dirty() && !draft.saving(), |button| {
                            button.on_click(cx.listener(move |ui, _, _, cx| {
                                ui.open_file_external(&root, &path, cx)
                            }))
                        }),
                )
            })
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
                    if draft.saving() {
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
                    .on_click(cx.listener(|ui, _, _, cx| ui.request_close_file_session(cx))),
            )
    }
    pub(crate) fn copy_document_reference(&mut self, context: bool, cx: &mut Context<Self>) {
        let (Some(key), Some(project)) = (&self.files.active_draft, self.project()) else {
            return;
        };
        let Some(path) = crate::input::ai_path(&key.path, false) else {
            self.show(self.t("无法复制此路径", "Cannot copy this path"), cx);
            return;
        };
        let source = self
            .files
            .current_draft()
            .filter(|_| self.files.preview.is_none())
            .map(|d| &d.buffer);
        let value = reference(&project.name, &path, source, context);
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

fn reference(project: &str, relative: &str, source: Option<&Buffer>, context: bool) -> String {
    let path = format!(
        "@{project}/{}",
        relative.strip_prefix('@').unwrap_or(relative)
    );
    let mut value = if context {
        format!("path: {path}")
    } else {
        path
    };
    let Some(b) = source else {
        return value;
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
        assert_eq!(reference("项目", "@src/a", Some(&b), false), "@项目/src/a");
        b.jump("中文".len(), true);
        assert_eq!(
            reference("项目", "@src/a", Some(&b), false),
            "@项目/src/a L1 中文"
        );
        assert_eq!(
            reference("项目", "@src/a", Some(&b), true),
            "path: @项目/src/a\nlines: L1"
        );
        assert_eq!(reference("项目", "@src/a", None, true), "path: @项目/src/a");
        b.select_all();
        assert_eq!(
            reference("项目", "@src/a", Some(&b), true),
            "path: @项目/src/a\nlines: L1-L2"
        );
    }

    #[test]
    fn unsupported_tabs_never_expose_text_or_enter_the_save_queue() {
        let mut tab = Document::new(1, Body::Unsupported(Issue::Unsupported));
        assert!(tab.draft_mut().is_none());
        assert!(!tab.saving() && !tab.dirty());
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
                Document::text(n as u64, Buffer::document("input")),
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
            .draft_mut()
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
