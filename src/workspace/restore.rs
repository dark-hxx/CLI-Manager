use super::{Context, Page, Path, PendingWrite, Settings, Workspace, WriteKind};
use anyhow::Result;
use std::{fs, io::Write};

impl Settings {
    pub(super) fn restore_over(&self, file: &Path) -> Result<()> {
        self.replace_with_backup(file, "workspace.before-restore-")
    }

    pub(super) fn import_over(&self, file: &Path) -> Result<()> {
        self.replace_with_backup(file, "workspace.before-import-")
    }

    fn replace_with_backup(&self, file: &Path, prefix: &str) -> Result<()> {
        self.validate()?;
        if file.try_exists()? {
            let dir = file
                .parent()
                .ok_or_else(|| anyhow::anyhow!("workspace.json"))?;
            let original = fs::read(file)?;
            Settings::from_bytes(&original)?;
            let mut backup = tempfile::Builder::new()
                .prefix(prefix)
                .suffix(".json")
                .tempfile_in(dir)?;
            backup.write_all(&original)?;
            backup.as_file().sync_all()?;
            backup.keep()?;
        }
        self.save(file)
    }
}

impl Workspace {
    pub(crate) fn restore_backup(&mut self, replacement: Settings, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        if self.files.has_unsaved(None) {
            self.show(
                self.t(
                    "请先保存或放弃未保存的文件编辑",
                    "Save or discard file edits before restoring",
                ),
                cx,
            );
            return;
        }
        if self.restoring
            || self.history_writing()
            || !self.tabs.is_empty()
            || self.picking
            || self.extensions.busy
            || self.storage_error.is_some()
            || self
                .writer
                .as_ref()
                .is_none_or(|w| w.completed != w.revision)
        {
            self.show(
                self.t(
                    "请关闭所有标签，等待后台操作完成并检查存储状态",
                    "Close tabs, let pending jobs finish and check storage",
                ),
                cx,
            );
            return;
        }
        let Some(writer) = &mut self.writer else {
            return;
        };
        let revision = writer.revision + 1;
        // Never coalesce a restore with a regular save. Only switch the UI on acknowledgement.
        if writer
            .queue
            .try_send((revision, replacement.clone(), WriteKind::Restore))
            .is_err()
        {
            self.show(self.t("存储繁忙，请重试", "Storage busy. Retry."), cx);
            return;
        }
        writer.pending = Some(PendingWrite::Restore(replacement));
        writer.revision = revision;
        self.restoring = true;
        cx.notify();
    }

    pub(crate) fn commit_cli_manager_import(
        &mut self,
        replacement: Settings,
        summary: crate::legacy_import::Summary,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.provider_writable(cx) {
            return false;
        }
        if self.restoring
            || self.history_writing()
            || self.picking
            || self.extensions.busy
            || self.storage_error.is_some()
            || self
                .writer
                .as_ref()
                .is_none_or(|w| w.completed != w.revision)
        {
            self.show(
                self.t(
                    "请等待后台操作完成并检查存储状态后再导入",
                    "Let pending jobs finish and check storage before importing",
                ),
                cx,
            );
            return false;
        }
        let Some(writer) = &mut self.writer else {
            return false;
        };
        let revision = writer.revision + 1;
        if writer
            .queue
            .try_send((revision, replacement.clone(), WriteKind::Import))
            .is_err()
        {
            self.show(self.t("存储繁忙，请重试", "Storage busy. Retry."), cx);
            return false;
        }
        writer.pending = Some(PendingWrite::Import(replacement, summary));
        writer.revision = revision;
        self.restoring = true;
        cx.notify();
        true
    }

    pub(super) fn finish_restore(
        &mut self,
        replacement: Settings,
        success: bool,
        cx: &mut Context<Self>,
    ) {
        self.restoring = false;
        if !success {
            self.show(
                self.t(
                    "恢复失败，保留当前工作区。请检查配置目录与备份冲突",
                    "Restore failed. Workspace unchanged. Check storage and backup conflicts.",
                ),
                cx,
            );
            return;
        }
        self.navigate(Page::Settings, cx);
        self.prefs = replacement;
        self.resolve_appearance();
        self.selected.clear();
        self.desktop = Default::default();
        self.strips.clear();
        // 已清除编辑和输入状态；主机字体列表和系统配色不能跟着工作区重置。
        let controls = std::mem::take(&mut self.preferences.controls);
        self.preferences = Default::default();
        self.preferences.controls = controls;
        self.sync_external_hooks(cx);
        self.refresh_hook_status(cx);
        self.catalog = Default::default();
        self.extensions = Default::default();
        self.templates = Default::default();
        self.prices = Default::default();
        self.sessions = Default::default();
        self.files = Default::default();
        self.git = Default::default();
        self.reload_project(cx);
        self.show(
            self.t(
                "已恢复；原配置如存在已在同目录另存",
                "Restored. Previous workspace, if present, was backed up alongside it.",
            ),
            cx,
        );
    }
}

#[test]
fn restore_preserves_original_and_never_overwrites_bad_data() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("workspace.json");
    let old = br#"{"version":5,"font_size":19}"#;
    fs::write(&file, old)?;
    let replacement = Settings::default();
    replacement.restore_over(&file)?;
    assert_eq!(Settings::load(&file)?.font_size, replacement.font_size);
    assert_eq!(fs::read(file.with_extension("v5.json"))?, old);
    let prior = fs::read_dir(dir.path())?
        .flatten()
        .find(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("workspace.before-restore-")
        })
        .unwrap();
    assert_eq!(fs::read(prior.path())?, old);
    fs::write(&file, "{")?;
    assert!(replacement.restore_over(&file).is_err());
    assert_eq!(fs::read(file)?, b"{");
    Ok(())
}

#[test]
fn import_preserves_original_and_never_overwrites_bad_data() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("workspace.json");
    let mut original = Settings::default();
    original.font_size = 19;
    original.save(&file)?;
    let expected_original = fs::read(&file)?;

    let mut replacement = Settings::default();
    replacement.font_size = 21;
    replacement.import_over(&file)?;
    assert_eq!(Settings::load(&file)?.font_size, 21);
    let prior = fs::read_dir(dir.path())?
        .flatten()
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("workspace.before-import-")
        })
        .unwrap();
    assert_eq!(fs::read(prior.path())?, expected_original);

    fs::write(&file, "{")?;
    assert!(replacement.import_over(&file).is_err());
    assert_eq!(fs::read(file)?, b"{");
    Ok(())
}
