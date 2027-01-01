//! A point-in-time view of CLI-Manager files, never a recursive disk scan.
use super::*;
use crate::workspace::Page;
use gpui::ClipboardItem;
use std::path::{Path, PathBuf};

const ENTRY_LIMIT: usize = 1024;

#[derive(Default)]
pub(crate) struct Storage {
    generation: u64,
    busy: bool,
    snapshot: Option<Snapshot>,
}

struct Snapshot {
    directory: Option<PathBuf>,
    default_dir: Option<PathBuf>,
    legacy: Option<PathBuf>,
    usage: Option<Usage>,
    time: String,
}

impl Snapshot {
    fn load() -> Self {
        let directory = crate::model::config_file()
            .ok()
            .and_then(|p| p.parent().map(Path::to_owned));
        let default_dir = crate::model::default_data_dir().ok();
        let legacy = dirs::data_local_dir()
            .filter(|_| crate::model::storage_override().is_none())
            .and_then(|dir| {
                ["CLI-Manager", "FarDock"]
                    .into_iter()
                    .map(|folder| dir.join(folder).join("workspace.json"))
                    .find(|path| {
                        path.parent() != directory.as_deref()
                            && crate::local_fs::local_drive_metadata(path)
                                .is_some_and(|m| m.is_file())
                    })
            });
        let usage = directory
            .as_deref()
            .and_then(|dir| Usage::scan(dir, ENTRY_LIMIT));
        Self {
            directory,
            default_dir,
            legacy,
            usage,
            time: jiff::Zoned::now().strftime("%H:%M:%S").to_string(),
        }
    }
}

#[derive(Default)]
struct Category {
    files: usize,
    bytes: u64,
}

#[derive(Default)]
struct Usage {
    workspace: Category,
    automatic: Category,
    manual: Category,
    partial: bool,
}

impl Usage {
    fn category(&mut self, name: &str) -> Option<&mut Category> {
        if name == "workspace.json" {
            return Some(&mut self.workspace);
        }
        if let Some(stem) = name.strip_suffix(".json")
            && (stem
                .strip_prefix("workspace.v")
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                || stem
                    .strip_prefix("workspace.before-restore-")
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric())))
        {
            return Some(&mut self.automatic);
        }
        let timestamp = name
            .strip_prefix("CLI-Manager-")
            .and_then(|suffix| suffix.strip_suffix(".climanager"))
            .or_else(|| name.strip_suffix(".fardock")?.strip_prefix("CLI-Manager-"))
            .or_else(|| name.strip_suffix(".fardock")?.strip_prefix("FarDock-"))?;
        (timestamp.len() == 22
            && timestamp.bytes().enumerate().all(|(i, b)| match i {
                8 | 15 => b == b'-',
                _ => b.is_ascii_digit(),
            }))
        .then_some(&mut self.manual)
    }

    fn scan(dir: &Path, limit: usize) -> Option<Self> {
        if dir.file_name().is_none()
            || !crate::local_fs::local_drive_metadata(dir).is_some_and(|m| m.is_dir())
        {
            return None;
        }
        let mut usage = Self::default();
        for (i, entry) in std::fs::read_dir(dir).ok()?.enumerate() {
            if i == limit {
                usage.partial = true;
                break;
            }
            let Ok(entry) = entry else {
                usage.partial = true;
                continue;
            };
            let Some(category) = entry
                .file_name()
                .to_str()
                .and_then(|name| usage.category(name))
            else {
                continue;
            };
            let Some(meta) = crate::local_fs::local_metadata(&entry.path()).filter(|m| m.is_file())
            else {
                usage.partial = true;
                continue;
            };
            category.files += 1;
            category.bytes = category.bytes.saturating_add(meta.len());
        }
        Some(usage)
    }
}

fn byte_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut size = bytes as f64;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB", "TiB"] {
        if size < 1024. {
            break;
        }
        size /= 1024.;
        unit = next;
    }
    format!("{size:.1} {unit}")
}

impl Workspace {
    pub(crate) fn refresh_data_storage(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.preferences.controls.storage;
        state.generation = state.generation.wrapping_add(1);
        let generation = state.generation;
        state.busy = true;
        let scan = cx.background_spawn(async move { Snapshot::load() });
        cx.spawn(async move |this, cx| {
            let snapshot = scan.await;
            let _ = this.update(cx, |ui, cx| {
                let state = &mut ui.preferences.controls.storage;
                if state.generation != generation {
                    return;
                }
                state.busy = false;
                if ui.page == Page::Settings && ui.section == Section::General {
                    state.snapshot = Some(snapshot);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn directory_row(&self, label: &'static str, path: &Path, p: Theme, cx: &Context<Self>) -> Div {
        let value = path.to_string_lossy().into_owned();
        let tip = format!("{} · {value}", self.t("复制路径", "Copy path"));
        row()
            .gap(px(8.))
            .child(icon(FOLDER, 15., p.muted))
            .child(text(label, 12., p.sub).flex_none())
            .child(
                row()
                    .id(label)
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .py(px(5.))
                    .px(px(6.))
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |el| el.bg(rgb(p.hover)))
                    .tooltip(p.tip(tip))
                    .child(text(&value, 12., p.text).flex_1().min_w_0().truncate())
                    .child(icon(COPY, 14., p.muted))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                        ui.show(ui.t("已复制目录路径", "Directory path copied"), cx);
                    })),
            )
    }

    fn storage_usage(&self, usage: &Usage, p: Theme) -> Div {
        let entries = [
            (self.t("工作区", "Workspace"), &usage.workspace, p.blue),
            (
                self.t("自动备份", "Auto backups"),
                &usage.automatic,
                p.green,
            ),
            (
                self.t("手动备份", "Manual backups"),
                &usage.manual,
                p.accent,
            ),
        ];
        col().gap(px(8.))
            .child(row().flex_wrap().gap(px(16.)).children(entries.into_iter().map(|(label, category, color)| {
                row().gap(px(5.)).child(dot(color))
                    .child(text(format!("{label} × {}", category.files), 12., p.sub))
                    .child(text(byte_size(category.bytes), 12., p.text).font_weight(FontWeight::MEDIUM))
            })))
            .child(text(self.t(
                "仅统计当前目录中按原名保存的 CLI-Manager 配置与备份，不含子目录。",
                "Only CLI-Manager settings and backups with original filenames in this folder are counted.",
            ), 12., p.muted))
            .when(usage.partial, |el| el.child(text(self.t(
                "部分结果：目录超过 1,024 项，或部分文件无法读取。",
                "Partial results: over 1,024 entries or some files were inaccessible.",
            ), 12., p.red)))
    }

    pub(super) fn data_storage(&self, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.preferences.controls.storage;
        let snapshot = state.snapshot.as_ref();
        let mut panel = col().py(px(14.)).gap(px(11.)).child(
            row()
                .gap(px(8.))
                .flex_wrap()
                .child(
                    text(self.t("本地工作区", "Local workspace"), 13., p.text)
                        .font_weight(FontWeight::MEDIUM),
                )
                .when_some(snapshot.filter(|s| s.directory.is_some()), |el, s| {
                    el.child(p.badge(if s.directory == s.default_dir {
                        self.t("默认目录", "Default")
                    } else {
                        self.t("自定义目录", "Custom")
                    }))
                })
                .child(div().flex_1())
                .when(state.busy, |el| {
                    el.child(text(self.t("正在统计…", "Checking…"), 12., p.muted))
                })
                .when(!state.busy, |el| {
                    el.when_some(snapshot, |el, s| el.child(text(&s.time, 12., p.muted)))
                        .child(
                            p.icon_button("refresh-storage", REFRESH)
                                .tooltip(p.tip(self.t("重新统计", "Refresh storage")))
                                .on_click(cx.listener(|ui, _, _, cx| ui.refresh_data_storage(cx))),
                        )
                }),
        );
        if let Some(snapshot) = snapshot {
            if let Some(dir) = &snapshot.directory {
                panel = panel.child(
                    col()
                        .px(px(10.))
                        .py(px(5.))
                        .rounded_md()
                        .bg(rgb(mix(p.panel, p.text, 4)))
                        .child(self.directory_row(self.t("当前目录", "Current folder"), dir, p, cx))
                        .when_some(
                            snapshot
                                .default_dir
                                .as_ref()
                                .filter(|default| *default != dir),
                            |el, default| {
                                el.child(separator(p)).child(self.directory_row(
                                    self.t("默认目录", "Default folder"),
                                    default,
                                    p,
                                    cx,
                                ))
                            },
                        ),
                );
            }
            panel = panel.child(if let Some(usage) = &snapshot.usage {
                self.storage_usage(usage, p)
            } else {
                text(self.t("无法统计此目录，请检查本机路径和访问权限后重试。", "Cannot inspect this folder. Check its local path and permissions, then retry."), 12., p.red)
            });
        }
        let reveal = snapshot.and_then(|s| {
            let dir = s.directory.as_ref()?;
            if s.usage.as_ref()?.workspace.files > 0 {
                Some((
                    dir.join("workspace.json"),
                    self.t("定位配置", "Show configuration"),
                ))
            } else {
                Some((dir.clone(), self.t("定位目录", "Show folder")))
            }
        });
        panel
            .when(self.storage_error.is_some(), |el| {
                el.child(text(
                    self.t(
                        "工作区读写异常，磁盘内容可能与当前设置不一致。",
                        "Workspace error. Files on disk may differ from current settings.",
                    ),
                    12.,
                    p.red,
                ))
            })
            .child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .when_some(reveal, |el, (path, label)| {
                        el.child(p.button("reveal-workspace", label).on_click(cx.listener(
                            move |_, _, _, cx| {
                                cx.reveal_path(&path);
                            },
                        )))
                    })
                    .when_some(snapshot.and_then(|s| s.legacy.clone()), |r, file| {
                        r.child(
                            p.button(
                                "legacy-workspace",
                                self.t("预览旧版工作区", "Preview legacy workspace"),
                            )
                            .tooltip(p.tip(file.display().to_string()))
                            .on_click(cx.listener(
                                move |ui, _, _, cx| ui.preview_legacy_workspace(file.clone(), cx),
                            )),
                        )
                    })
                    .child(
                        p.button("backup-workspace", self.t("备份与恢复", "Backup & restore"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.reset_input();
                                ui.section = Section::Backup;
                                cx.notify();
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn manual_backup_names_accept_product_name() {
        let mut usage = Usage::default();
        let name = "CLI-Manager-20261217-013000-099009.climanager";
        usage.category(name).unwrap().files += 1;
        assert!(usage.category("CLI-Manager-other.climanager").is_none());
        assert!(
            usage
                .category("FarDock-20261217-013000-099009.climanager")
                .is_none()
        );
        for prefix in ["CLI-Manager", "FarDock"] {
            assert!(
                usage
                    .category(&format!("{prefix}-20261217-013000-099009.fardock"))
                    .is_some()
            );
        }
        assert_eq!(usage.manual.files, 1);
    }

    #[test]
    fn usage_only_counts_owned_names_in_the_top_directory() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path();
        for (name, size) in [
            ("workspace.json", 1024),
            ("workspace.v6.json", 22),
            ("workspace.before-restore-aB3Zx9.json", 8),
            ("CLI-Manager-20261215-013000-099009.climanager", 77),
            ("workspace.lock", 10),
            ("workspace.vtmp.json", 10),
            ("workspace.before-restore-.json", 10),
            ("CLI-Manager-other.climanager", 10),
            ("example.climanager", 10),
        ] {
            fs::write(dir.join(name), vec![0; size])?;
        }
        fs::create_dir(dir.join("nested"))?;
        fs::write(dir.join("nested/workspace.json"), [0; 5])?;
        let usage = Usage::scan(dir, ENTRY_LIMIT).unwrap();
        assert!(!usage.partial);
        assert_eq!(usage.workspace.files, 1);
        assert_eq!(byte_size(usage.workspace.bytes), "1.0 KiB");
        assert_eq!(usage.automatic.files, 2);
        assert_eq!(usage.automatic.bytes, 30);
        assert_eq!(usage.manual.files, 1);
        assert_eq!(usage.manual.bytes, 77);
        fs::write(dir.join("workspace.json"), [0; 10])?;
        assert_eq!(Usage::scan(dir, ENTRY_LIMIT).unwrap().workspace.bytes, 10);
        Ok(())
    }

    #[test]
    fn empty_partial_and_unavailable_storage_are_distinct() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path();
        let empty = Usage::scan(dir, 1).unwrap();
        assert!(!empty.partial);
        assert_eq!(empty.workspace.files, 0);
        assert_eq!(byte_size(empty.workspace.bytes), "0 B");
        assert!(Usage::scan(&dir.join("missing"), 1).is_none());
        fs::write(dir.join("workspace.json"), [0])?;
        assert!(!Usage::scan(dir, 1).unwrap().partial);
        fs::write(dir.join("workspace.v1.json"), [0])?;
        assert!(Usage::scan(dir, 1).unwrap().partial);
        assert!(Usage::scan(&dir.join("workspace.json"), 1).is_none());
        Ok(())
    }
}
