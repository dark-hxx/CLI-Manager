//! Tree gestures carry project-relative paths. The transfer layer rechecks the
//! actual filesystem; a hover never reads a folder or the system clipboard.
use super::*;
use gpui::{ExternalPaths, Render, Stateful, Window};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone)]
pub(crate) struct FileDrag {
    pub(crate) project: u64,
    pub(crate) root: PathBuf,
    pub(crate) entries: Arc<[(PathBuf, bool)]>,
}

struct Preview {
    label: String,
    folder: bool,
    theme: Theme,
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.theme;
        gpui::anchored()
            .position(window.mouse_position())
            .offset(gpui::point(px(14.), px(18.)))
            .child(
                row()
                    .rounded_lg()
                    .shadow_md()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .h(px(28.))
                    .px(px(10.))
                    .gap(px(6.))
                    .child(icon(if self.folder { FOLDER } else { FILE }, 14., p.accent))
                    .child(text(&self.label, 12., p.text).max_w(px(180.)).truncate()),
            )
    }
}

fn destination(entry: Option<&Entry>) -> PathBuf {
    match entry {
        Some(e) if e.folder => e.relative.clone(),
        Some(e) => e.relative.parent().unwrap_or(Path::new("")).to_owned(),
        None => PathBuf::new(),
    }
}

impl Files {
    // Keep visual order for multi-path terminal drops. All visible rows in a
    // render share this one selection, rather than cloning it for every row.
    fn drag_selection(&self, project: u64, root: &Path) -> Option<FileDrag> {
        if self.marked.len() < 2 {
            return None;
        }
        let paths: HashSet<_> = self.selected_paths().into_iter().collect();
        let entries: Vec<_> = self
            .tree
            .iter()
            .filter(|e| paths.contains(&e.relative))
            .map(|e| (e.relative.clone(), e.folder))
            .collect();
        if entries.len() != paths.len() {
            return None;
        }
        Some(FileDrag {
            project,
            root: root.into(),
            entries: entries.into(),
        })
    }
}

impl Workspace {
    pub(crate) fn files_draggable(&self) -> bool {
        self.in_files()
            && self.remote_scope().is_none()
            && self.project().is_some_and(|project| project.ssh.is_none())
            && self.menu.is_none()
            && self.confirm.is_none()
            && self.files.editor.is_none()
            && !self.files.writing
            && self.files.pending.is_none()
    }

    pub(super) fn file_drag_selection(&self) -> Option<FileDrag> {
        self.files
            .drag_selection(self.project_id()?, self.project_dir()?)
    }

    pub(super) fn file_drag_source(
        &self,
        item: Stateful<Div>,
        entry: &Entry,
        group: Option<&FileDrag>,
        p: Theme,
    ) -> Stateful<Div> {
        let (Some(project), Some(root)) = (self.project_id(), self.project_dir()) else {
            return item;
        };
        let drag = if self.files.marked.len() > 1 && self.files.marked.contains(&entry.relative) {
            let Some(group) = group else {
                return item;
            };
            group.clone()
        } else {
            FileDrag {
                project,
                root: root.into(),
                entries: Arc::from([(entry.relative.clone(), entry.folder)]),
            }
        };
        self.drag_source(item, drag, p)
    }

    pub(crate) fn project_file_drag_source(
        &self,
        item: Stateful<Div>,
        relative: PathBuf,
        folder: bool,
        p: Theme,
    ) -> Stateful<Div> {
        let (Some(project), Some(root)) = (self.project_id(), self.project_dir()) else {
            return item;
        };
        self.drag_source(
            item,
            FileDrag {
                project,
                root: root.into(),
                entries: Arc::from([(relative, folder)]),
            },
            p,
        )
    }

    fn drag_source(&self, item: Stateful<Div>, drag: FileDrag, p: Theme) -> Stateful<Div> {
        let Some((first, folder)) = drag.entries.first() else {
            return item;
        };
        let folder = *folder;
        let total = drag.entries.len();
        let label = if total > 1 {
            if matches!(self.lang(), crate::model::Language::Chinese) {
                format!("已选中 {total} 项")
            } else {
                format!("{total} selected")
            }
        } else {
            first
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        item.on_drag(drag, move |_, _, _, cx| {
            cx.new(|_| Preview {
                label: label.clone(),
                folder,
                theme: p,
            })
        })
    }

    pub(super) fn file_drop_zone(
        &self,
        area: Div,
        entry: Option<&Entry>,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        if !self.files_draggable() {
            return area;
        }
        let Some(project) = self.project_id() else {
            return area;
        };
        let target = destination(entry);
        let external = target.clone();
        let fill = crate::settings::mix(p.bg, p.accent, 38);
        let rows = self.files.tree.len();
        let area = area.when(entry.is_none() && rows > 0, |el| {
            let list = self.files.tree_scroll.clone();
            // The tree surrounds the rows. Only the empty space below them
            // denotes the root, including when the list is scrolled.
            el.can_drop(move |_, window, _| {
                let scroll = &list.0.borrow().base_handle;
                let bottom = scroll.bounds().top()
                    + scroll.offset().y
                    + px(crate::dock::TREE_ROW * rows as f32);
                window.mouse_position().y >= bottom
            })
        });
        area.drag_over::<FileDrag>(move |s, drag, _, _| {
            if drag.project == project {
                s.bg(rgb(fill))
            } else {
                s
            }
        })
        .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(rgb(fill)))
        .on_drop(cx.listener(move |ui, drag: &FileDrag, window, cx| {
            cx.stop_propagation();
            if ui.files_draggable()
                && ui.project_id() == Some(project)
                && drag.project == project
                && ui.project_dir() == Some(&drag.root)
            {
                window.focus(&ui.focus, cx);
                ui.drop_tree_files(drag, target.clone(), cx);
            }
        }))
        .on_drop(cx.listener(move |ui, paths: &ExternalPaths, window, cx| {
            cx.stop_propagation();
            if ui.files_draggable() && ui.project_id() == Some(project) && !paths.paths().is_empty()
            {
                window.focus(&ui.focus, cx);
                ui.drop_external_files(paths.paths().to_vec(), external.clone(), cx);
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, folder: bool) -> Entry {
        Entry {
            relative: name.into(),
            name: name.into(),
            folder,
            depth: 0,
            expanded: false,
        }
    }

    #[test]
    fn drops_use_the_compact_leaf_or_parent_and_blank_means_root() {
        assert_eq!(
            destination(Some(&item("src/子目录", true))),
            Path::new("src/子目录")
        );
        assert_eq!(
            destination(Some(&item("src/子目录/a.rs", false))),
            Path::new("src/子目录")
        );
        assert_eq!(destination(Some(&item("README", false))), Path::new(""));
        assert_eq!(destination(None), Path::new(""));
    }

    #[test]
    fn group_snapshot_keeps_visual_order_and_drops_covered_children() {
        let mut files = Files::default();
        files.tree.extend([
            item("src", true),
            item("src/a", false),
            item("a b.md", false),
        ]);
        files
            .marked
            .extend(files.tree.iter().map(|e| e.relative.clone()));
        let group = files.drag_selection(9, Path::new("demo")).unwrap();
        files.marked.clear();
        assert_eq!(
            &*group.entries,
            &[
                (PathBuf::from("src"), true),
                (PathBuf::from("a b.md"), false)
            ]
        );
        assert_eq!(group.root, Path::new("demo"));
        assert_eq!(group.project, 9);
    }
}
