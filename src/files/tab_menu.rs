use super::{editor::Key, *};
use gpui::{Pixels, Point, anchored, deferred};

pub(crate) struct DocumentMenu {
    key: Key,
    cursor: usize,
}

pub(crate) struct CloseDocuments(Vec<Key>, Vec<DiffKey>);

impl CloseDocuments {
    pub(crate) fn description(&self, ui: &Workspace) -> String {
        let dirty = self
            .0
            .iter()
            .filter(|k| ui.files.drafts.get(k).is_some_and(|d| d.dirty()))
            .map(|k| k.path.display().to_string())
            .collect::<Vec<_>>();
        if dirty.is_empty() {
            ui.t("关闭文件与差异标签？", "Close file and diff tabs?")
                .to_owned()
        } else {
            format!(
                "{} {}\n{}",
                ui.t("未保存文件：", "Unsaved files:"),
                dirty.len(),
                dirty.into_iter().take(3).collect::<Vec<_>>().join("\n")
            )
        }
    }
}

#[derive(Clone, Copy)]
enum Close {
    Current,
    Others,
    Left,
    Right,
}

#[test]
fn tab_close_groups_use_clicked_file_not_current_editor() {
    let keys = ["z", "a", "b"].map(|path| Key {
        project: 3,
        root: "repo".into(),
        path: path.into(),
    });
    assert_eq!(Close::Left.targets(&keys, &keys[1]), keys[..1]);
    assert_eq!(Close::Right.targets(&keys, &keys[1]), keys[2..]);
    assert_eq!(
        Close::Others.targets(&keys, &keys[1]),
        [keys[0].clone(), keys[2].clone()]
    );
    assert!(Close::Current.targets(&keys[1..], &keys[0]).is_empty());
}

impl Close {
    fn targets(self, keys: &[Key], target: &Key) -> Vec<Key> {
        let Some(at) = keys.iter().position(|key| key == target) else {
            return vec![];
        };
        match self {
            Self::Current => vec![target.clone()],
            Self::Others => keys.iter().filter(|key| *key != target).cloned().collect(),
            Self::Left => keys[..at].to_vec(),
            Self::Right => keys[at + 1..].to_vec(),
        }
    }
}

impl Workspace {
    pub(super) fn document_popup(
        &mut self,
        key: Key,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.popup(0, position, cx);
        self.files.typing = self.file_pane_visible();
        if let Some(menu) = &mut self.menu {
            menu.documents = Some(DocumentMenu { key, cursor: 0 });
        }
    }

    fn document_actions(&self) -> [(Close, &'static str); 4] {
        [
            (Close::Current, self.t("关闭文件", "Close file")),
            (Close::Others, self.t("关闭其它文件", "Close others")),
            (Close::Left, self.t("关闭左侧文件", "Close to the left")),
            (Close::Right, self.t("关闭右侧文件", "Close to the right")),
        ]
    }

    pub(crate) fn document_menu_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.as_ref().and_then(|m| m.documents.as_ref()) else {
            return;
        };
        let items = self.document_actions();
        let keys = self.file_keys();
        match key {
            "escape" => self.menu = None,
            "enter" => {
                let selected = items[menu.cursor].0.targets(&keys, &menu.key);
                self.request_close_documents(selected, cx);
            }
            "up" | "down" => {
                let step = if key == "up" { items.len() - 1 } else { 1 };
                let next = (1..=items.len())
                    .map(|i| (menu.cursor + i * step) % items.len())
                    .find(|i| !items[*i].0.targets(&keys, &menu.key).is_empty());
                if let Some(i) = next
                    && let Some(m) = self.menu.as_mut().and_then(|m| m.documents.as_mut())
                {
                    m.cursor = i;
                }
            }
            _ => return,
        }
        cx.notify();
    }

    pub(crate) fn document_menu(
        &self,
        menu: &DocumentMenu,
        at: Point<Pixels>,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let keys = self.file_keys();
        let list = col()
            .id("document-menu")
            .occlude()
            .w(px(174.))
            .p(px(4.))
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .bg(rgb(p.rail))
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.menu = None;
                cx.notify();
            }))
            .children(self.document_actions().into_iter().enumerate().map(
                |(i, (action, label))| {
                    let targets = action.targets(&keys, &menu.key);
                    row()
                        .id(("document-close", i))
                        .rounded_md()
                        .px(px(10.))
                        .h(px(28.))
                        .child(text(label, 12., p.text))
                        .when(menu.cursor == i, |r| r.bg(rgb(p.active)))
                        .when(targets.is_empty(), |r| r.opacity(0.45))
                        .when(!targets.is_empty(), |r| {
                            r.cursor_pointer()
                                .hover(move |s| s.bg(rgb(p.hover)))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.request_close_documents(targets.clone(), cx)
                                }))
                        })
                },
            ));
        deferred(
            anchored()
                .position(at)
                .snap_to_window_with_margin(px(7.))
                .child(list),
        )
        .with_priority(1)
        .into_any_element()
    }

    pub(super) fn request_close_file_session(&mut self, cx: &mut Context<Self>) {
        let keys = self.file_keys();
        let diffs = self
            .files
            .diff_tabs
            .keys()
            .filter(|key| {
                Some(key.project) == self.project_id()
                    && Some(key.root.as_path()) == self.project_dir()
            })
            .cloned()
            .collect();
        self.request_close_tabs(keys, diffs, cx);
    }

    pub(super) fn request_close_documents(&mut self, keys: Vec<Key>, cx: &mut Context<Self>) {
        self.request_close_tabs(keys, Vec::new(), cx);
    }

    fn request_close_tabs(&mut self, keys: Vec<Key>, diffs: Vec<DiffKey>, cx: &mut Context<Self>) {
        self.menu = None;
        if (keys.is_empty() && diffs.is_empty())
            || keys
                .iter()
                .any(|k| self.files.drafts.get(k).is_none_or(|d| d.saving()))
        {
            cx.notify();
            return;
        }
        if keys.iter().any(|k| self.files.drafts[k].dirty()) {
            self.ask(
                crate::workspace::Confirm::CloseDocuments(CloseDocuments(keys, diffs)),
                cx,
            );
        } else {
            self.finish_close_documents(CloseDocuments(keys, diffs), cx);
        }
    }

    pub(crate) fn finish_close_documents(
        &mut self,
        request: CloseDocuments,
        cx: &mut Context<Self>,
    ) {
        if request.0.iter().any(|k| {
            self.text_file_key(&k.path).as_ref() != Some(k)
                || self.files.drafts.get(k).is_none_or(|d| d.saving())
        }) {
            return;
        }
        let closing_active = self
            .files
            .active_draft
            .as_ref()
            .is_some_and(|key| request.0.contains(key))
            || self
                .files
                .active_diff
                .as_ref()
                .is_some_and(|key| request.1.contains(key));
        for k in request.0 {
            self.files.drafts.remove(&k);
        }
        for k in request.1 {
            self.files.diff_tabs.remove(&k);
        }
        if closing_active {
            self.files.leave_pane();
            self.reset_input();
            self.resume_file_pane(cx);
        }
        cx.notify();
    }
}
