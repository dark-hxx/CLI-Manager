//! File clipboard precedence: our unchanged snapshot, then native file URLs,
//! then bitmap data. Text is never interpreted as a filesystem path.
use super::{
    batch::{Item, Mode, Replacements},
    commands::FileClipboard,
    *,
};
use crate::platform::file_clipboard as native;
use gpui::{ClipboardEntry, ExternalPaths};
use std::time::Duration;

const LIMIT: usize = 4096;

enum Input {
    Paths(Vec<PathBuf>),
    Bitmap(Vec<u8>),
}

fn extract(item: ClipboardItem) -> Option<Input> {
    let mut bitmap = None;
    for entry in item.into_entries() {
        match entry {
            ClipboardEntry::ExternalPaths(ExternalPaths(paths)) if !paths.is_empty() => {
                return Some(Input::Paths(paths.into_vec()));
            }
            ClipboardEntry::Image(image) if bitmap.is_none() => {
                bitmap = Some(Input::Bitmap(image.bytes))
            }
            _ => {}
        }
    }
    bitmap
}

fn validate(selection: &Selection, cut: bool) -> Result<Vec<PathBuf>, Issue> {
    let root = operations::checked_root(&selection.root)?;
    let (paths, _pins) = transfer::selection(&root, &selection.paths)?;
    let mut budget = MAX_ROWS;
    for path in paths {
        if cut {
            // A Shell move may remove the source outside our own mutation layer.
            transfer::inspect(&path, None, 0, &mut budget)?;
        }
    }
    Ok(selection
        .paths
        .iter()
        .map(|p| selection.root.join(p))
        .collect())
}

impl Workspace {
    pub(super) fn copy_entries(&mut self, source: Selection, cut: bool, cx: &mut Context<Self>) {
        let count = source.paths.len();
        if count == 0 || count > LIMIT {
            self.show(self.t("最多复制 4096 项", "Copy up to 4096 items"), cx);
            return;
        }
        if cut && source.paths.iter().any(|path| self.file_in_use(path)) {
            self.show(Issue::Unsaved.message(self), cx);
            return;
        }
        let previous = native::revision();
        let serial = self.files.serial;
        self.files.writing = true;
        let task = cx.background_spawn(async move {
            let paths = validate(&source, cut);
            (source, paths)
        });
        cx.spawn(async move |this, cx| {
            let (source, paths) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if serial != ui.files.serial {
                    return;
                }
                ui.files.writing = false;
                cx.notify();
                if !source.current(ui) {
                    return;
                }
                let paths = match paths {
                    Ok(paths) => paths,
                    Err(issue) => {
                        ui.show(issue.message(ui), cx);
                        return;
                    }
                };
                if previous != native::revision() {
                    ui.show(Issue::Clipboard.message(ui), cx);
                    return;
                }
                let published = native::publish(&paths, cut);
                let Some(revision) = published.as_ref().ok().copied().or_else(native::revision)
                else {
                    ui.show(Issue::Clipboard.message(ui), cx);
                    return;
                };
                let published = published.is_ok();
                ui.files.clipboard = Some(FileClipboard {
                    _watch: Self::watch_clipboard(revision, cx),
                    source,
                    cut,
                    revision,
                    published,
                });
                let msg = match (published, cut) {
                    (true, true) => ui.t("已剪切到系统剪贴板", "Cut to system clipboard"),
                    (true, false) => ui.t("已复制到系统剪贴板", "Copied to system clipboard"),
                    (false, true) => ui.t("已剪切，仅限本项目粘贴", "Cut within this project only"),
                    (false, false) => {
                        ui.t("已复制，仅限本项目粘贴", "Copied within this project only")
                    }
                };
                ui.show(format!("{msg} ({count})"), cx);
            });
        })
        .detach();
    }

    fn watch_clipboard(revision: u64, cx: &mut Context<Self>) -> gpui::Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;
                if !this
                    .update(cx, |ui, cx| {
                        if ui
                            .files
                            .clipboard
                            .as_ref()
                            .is_none_or(|c| c.revision != revision)
                        {
                            return false;
                        }
                        if native::revision().is_some_and(|r| r != revision) {
                            ui.files.clipboard = None;
                            cx.notify();
                            return false;
                        }
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
    }

    pub(super) fn paste_entries(&mut self, dest: PathBuf, cx: &mut Context<Self>) {
        let revision = native::revision();
        if let Some(clip) = self.files.clipboard.as_ref()
            && revision == Some(clip.revision)
            && clip.source.current(self)
        {
            let batch = Replacements::paths(
                clip.source.clone(),
                dest,
                if clip.cut { Mode::Move } else { Mode::Copy },
                clip.cut.then_some(clip.revision),
            );
            self.start_batch(batch, cx);
            return;
        }
        self.files.clipboard = None;
        let Ok(paths) = native::read_paths() else {
            self.show(Issue::Clipboard.message(self), cx);
            return;
        };
        let input = if paths.is_empty() {
            cx.read_from_clipboard().and_then(extract)
        } else {
            Some(Input::Paths(paths))
        };
        if native::revision() != revision {
            self.show(Issue::Clipboard.message(self), cx);
            return;
        }
        match input {
            Some(Input::Paths(paths)) => self.drop_external_files(paths, dest, cx),
            Some(Input::Bitmap(bytes)) => {
                let (Some(id), Some(root)) = (self.project_id(), self.project_dir()) else {
                    return;
                };
                let name = format!(
                    "screenshot-{}-{}.png",
                    jiff::Zoned::now().strftime("%Y%m%d-%H%M%S"),
                    &uuid::Uuid::new_v4().simple().to_string()[..8]
                );
                let item = Item::new(PathBuf::new(), dest.join(name));
                self.start_batch(
                    Replacements::new(id, root.into(), Mode::Screenshot(bytes), vec![item]),
                    cx,
                );
            }
            None => self.show(
                self.t(
                    "剪贴板中没有文件或图片",
                    "No files or images on the clipboard",
                ),
                cx,
            ),
        }
    }

    pub(super) fn drop_external_files(
        &mut self,
        paths: Vec<PathBuf>,
        dest: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() || paths.len() > LIMIT {
            self.show(
                self.t("一次最多导入 4096 项", "Import up to 4096 items at once"),
                cx,
            );
            return;
        }
        let (Some(project), Some(root)) = (self.project_id(), self.project_dir()) else {
            return;
        };
        let source = Selection {
            project,
            root: root.into(),
            paths,
        };
        self.start_batch(Replacements::paths(source, dest, Mode::External, None), cx);
    }

    pub(super) fn drop_tree_files(
        &mut self,
        drag: &FileDrag,
        dest: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if !self.files_draggable() {
            return;
        }
        let source = Selection {
            project: drag.project,
            root: drag.root.clone(),
            paths: drag.entries.iter().map(|(path, _)| path.clone()).collect(),
        };
        self.start_batch(Replacements::paths(source, dest, Mode::Move, None), cx);
    }
}

#[test]
fn text_is_not_a_file_source_and_file_lists_beat_bitmap_previews() {
    assert!(extract(ClipboardItem::new_string("C:/someone/report.txt".into())).is_none());
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Bmp, vec![7, 8, 9]);
    assert!(
        matches!(extract(ClipboardItem::new_image(&image)), Some(Input::Bitmap(bytes)) if bytes == [7, 8, 9])
    );
    let mut clip = ClipboardItem::new_image(&image);
    clip.entries
        .push(ClipboardEntry::ExternalPaths(ExternalPaths(
            vec![PathBuf::from("sample")].into(),
        )));
    assert!(matches!(extract(clip),Some(Input::Paths(paths)) if paths==[PathBuf::from("sample")]));
}
