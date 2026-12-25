//! A path is delivered only from a native, single-selection user gesture.
use super::{Control, Pick, Popup, Workspace};
use gpui::{Context, PathPromptOptions};
use std::path::Path;

fn allowed(path: &Path, extension: &str) -> bool {
    path.is_absolute()
        && path
            .to_str()
            .is_some_and(|s| crate::plugins::contributions::label(s, 4096))
        && (extension.is_empty()
            || path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(extension)))
}

impl Popup {
    // Losing activation collapses any dropdown. Its option rows may have
    // shifted the clicked row, so never route a native result by row number.
    fn path_field(&self, id: &str) -> Option<usize> {
        self.rows.iter().position(
            |row| matches!(&row.pick, Pick::Field(Control::Path { id: key, .. }) if key == id),
        )
    }
}

impl Workspace {
    pub(super) fn choose_panel_path(&mut self, mut p: Popup, index: usize, cx: &mut Context<Self>) {
        if self.picking {
            self.plugins.popup = Some(p);
            return;
        }
        let Pick::Field(Control::Path {
            id,
            directory,
            extension,
            ..
        }) = &p.rows[index].pick
        else {
            return;
        };
        let (id, directory, extension) = (id.clone(), *directory, extension.clone());
        let owner = p.owner.clone();
        let epoch = self.plugins.surface_epoch;
        p.dismiss_dropdown();
        p.live.picking = true;
        self.picking = true;
        self.plugins.popup = Some(p);
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: false,
            prompt: Some(
                format!(
                    "{} {}",
                    self.t("选择并发送路径给", "Share path with"),
                    owner.0
                )
                .into(),
            ),
        });
        cx.spawn(async move |weak, cx| {
            let result = selected.await;
            let _ = weak.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                let project = ui.project_id();
                let Some(p) = ui.plugins.popup.as_mut().filter(|p| p.live.picking) else {
                    return;
                };
                p.live.picking = false;
                if epoch != ui.plugins.surface_epoch
                    || p.owner != owner
                    || p.project != project
                    || ui.plugins.busy
                    || !ui
                        .plugins
                        .items
                        .iter()
                        .any(|it| p.matches(it) && it.active())
                {
                    return;
                }
                let Some(field) = p.path_field(&id) else {
                    return;
                };
                match result {
                    Ok(Ok(None)) => {}
                    Ok(Ok(Some(paths))) if paths.len() == 1 && allowed(&paths[0], &extension) => {
                        p.cursor = field;
                        if !ui.workspace_writable() {
                            return;
                        }
                        ui.invoke_panel_action(
                            owner.0,
                            owner.1,
                            id,
                            Some(paths[0].to_string_lossy().into_owned()),
                            cx,
                        );
                    }
                    Ok(Ok(Some(_))) if !extension.is_empty() => {
                        ui.show(
                            format!(
                                "{} .{} {}",
                                ui.t("请选择有效的", "Choose a valid"),
                                extension,
                                ui.t("文件", "file")
                            ),
                            cx,
                        );
                    }
                    _ => ui.show(
                        ui.t("无法选择路径，请重试", "Could not select path. Try again."),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }
}

#[test]
fn selected_path_is_absolute_and_matches_the_declared_extension() {
    let root = std::env::temp_dir();
    assert!(allowed(&root, ""));
    assert!(allowed(&root.join("测试 a.ZIP"), "zip"));
    assert!(!allowed(&root.join("a.zip.exe"), "zip"));
    assert!(!allowed(Path::new("a.zip"), "zip"));
    assert!(!allowed(&root.join("bad\n.zip"), "zip"));
}
