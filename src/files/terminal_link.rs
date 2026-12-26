//! 打开终端输出中的本地路径。不运行文件，程序和脚本也只定位或查看。
use super::{editor::Key, markdown::Destination, pane::Payload, *};

enum Place {
    Folder,
    Document(PathBuf),
    Elsewhere,
}

fn place(path: &Path, project: Option<(u64, PathBuf)>) -> Option<Place> {
    let meta =
        crate::local_fs::local_drive_metadata(path).or_else(|| crate::wsl::metadata(path))?;
    if meta.is_dir() {
        return Some(Place::Folder);
    }
    // 用磁盘上的真实大小写定位，避免同一文件打开两个标签。
    let document = project.and_then(|(project, root)| {
        let relative = path
            .canonicalize()
            .ok()?
            .strip_prefix(root.canonicalize().ok()?)
            .ok()?
            .to_owned();
        let key = Key {
            project,
            root,
            path: relative,
        };
        Payload::load(&key).is_ok().then_some(key.path)
    });
    Some(document.map_or(Place::Elsewhere, Place::Document))
}

impl Workspace {
    pub(crate) fn open_terminal_path(
        &mut self,
        id: u64,
        path: PathBuf,
        line: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let project = self
            .project_id()
            .zip(self.project_dir().map(Path::to_owned));
        let owner = project.clone();
        let target = path.clone();
        let task = cx.background_spawn(async move { place(&target, owner) });
        cx.spawn(async move |this, cx| {
            let place = task.await;
            let _ = this.update(cx, |ui, cx| {
                // 检查期间可能已切换标签、项目或打开确认框。
                if ui.active() != Some(id)
                    || ui.page != crate::workspace::Page::Desk
                    || ui.confirm.is_some()
                    || ui.project_id().zip(ui.project_dir().map(Path::to_owned)) != project
                {
                    return;
                }
                match place {
                    Some(Place::Document(file)) => {
                        ui.open_target(file, line.map(Destination::line), cx);
                    }
                    Some(Place::Folder) => cx.open_with_system(&path),
                    Some(Place::Elsewhere) => cx.reveal_path(&path),
                    None => ui.show(
                        ui.t(
                            "文件不存在，或位于不支持的网络、链接目录",
                            "File not found, or on an unsupported network or linked folder",
                        ),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }
}

#[test]
fn terminal_paths_edit_project_text_and_only_locate_everything_else() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let base = dir.path().canonicalize()?;
    #[cfg(windows)]
    let base = PathBuf::from(base.to_str().unwrap().trim_start_matches(r"\\?\"));
    let root = base.join("项目 1");
    fs::create_dir_all(root.join("src"))?;
    fs::write(root.join("src/main.rs"), "fn main() {}\n")?;
    fs::write(root.join("tool.exe"), b"MZ\0\0\xff\0")?;
    fs::write(base.join("outside.txt"), "x")?;
    let open = |path: &Path| place(path, Some((1, root.clone())));
    assert!(matches!(
        open(&root.join("src/main.rs")),
        Some(Place::Document(path)) if path == Path::new("src").join("main.rs")
    ));
    assert!(matches!(
        open(&root.join("tool.exe")),
        Some(Place::Elsewhere)
    ));
    assert!(matches!(
        open(&base.join("outside.txt")),
        Some(Place::Elsewhere)
    ));
    assert!(matches!(open(&root), Some(Place::Folder)));
    assert!(open(&root.join("missing.rs")).is_none());
    Ok(())
}
