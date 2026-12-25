//! The panel edits a draft. Only an explicitly saved, validated snapshot may
//! be used by the next acknowledged installation.
use crate::{
    App, View, clean,
    local::deployment::{SETTINGS, Source},
};
use anyhow::{Context, Result, bail, ensure};
use std::path::Path;

#[derive(Default)]
pub(super) struct Sources {
    pub active: Source,
    draft: Source,
    pub editing: bool,
    invalid: bool,
}

impl Sources {
    pub fn load() -> Self {
        match Source::read(Path::new(SETTINGS)) {
            Ok(active) => Self {
                active,
                ..Default::default()
            },
            Err(_) => Self {
                invalid: true,
                editing: true,
                ..Default::default()
            },
        }
    }

    pub fn edit(
        &mut self,
        action: &str,
        text: Option<&str>,
    ) -> Result<(&'static str, &'static str)> {
        if action == "source.edit" {
            self.draft = self.active.clone();
            self.editing = true;
            return Ok((
                "修改后保存，不会自动安装。",
                "Save changes before installing.",
            ));
        }
        ensure!(self.editing, "请重新展开来源 / Edit the source again");
        match action {
            "source.cancel" => {
                self.editing = self.invalid;
                self.draft = self.active.clone();
                return Ok(("未更改下载来源", "Source unchanged"));
            }
            "source.save" => {
                self.draft.save(&Path::new(".").join(SETTINGS))?;
                self.active = self.draft.clone();
                self.invalid = false;
                self.editing = false;
                return Ok((
                    "来源已保存，未下载或安装。",
                    "Source saved. Nothing downloaded or installed.",
                ));
            }
            "source.reset" => self.draft = Source::default(),
            "source.auto" => {
                self.draft.url.clear();
                self.draft.digest.clear();
            }
            _ => {
                let s = text.context("Missing input")?.trim();
                ensure!(
                    !s.is_empty() && s.len() <= 320 && !s.chars().any(char::is_control),
                    "请输入有效内容 / Enter a valid value"
                );
                let draft = &mut self.draft;
                match action {
                    "source.repo" => {
                        let repo = s
                            .trim_end_matches('/')
                            .strip_prefix("https://github.com/")
                            .unwrap_or(s);
                        let repo = repo.strip_suffix(".git").unwrap_or(repo);
                        ensure!(
                            Source::valid_repository(repo),
                            "仓库应为 owner/repo / Enter owner/repo"
                        );
                        if draft.repository != repo {
                            draft.repository = repo.into();
                            draft.url.clear();
                            draft.digest.clear();
                        }
                    }
                    "source.version" => {
                        ensure!(
                            crate::local::deployment::valid_version(s),
                            "版本号无效 / Invalid version"
                        );
                        if draft.version != s {
                            draft.version = s.into();
                            draft.url.clear();
                            draft.digest.clear();
                        }
                    }
                    "source.url" => {
                        let mut candidate = draft.clone();
                        candidate.url = s.trim_matches('"').into();
                        candidate.github_asset()?;
                        if candidate.url != draft.url {
                            candidate.digest.clear();
                        }
                        *draft = candidate;
                    }
                    "source.sha" => {
                        ensure!(
                            s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()),
                            "校验值应为 64 位十六进制 / Expected 64 hex digits"
                        );
                        draft.digest = s.to_ascii_lowercase();
                    }
                    _ => bail!("Unknown source action"),
                }
            }
        }
        Ok((
            "草稿未保存 · 更换仓库或版本会清空路径和校验值。",
            "Unsaved · Changing repository or version resets URL and checksum.",
        ))
    }
}

impl App {
    pub fn package_controls(&self, mut v: View, installed: Option<&str>, running: bool) -> View {
        let source = &self.sources.active;
        if let Some(name) = installed.filter(|_| !running) {
            v.0.body
                .push_str(&format!("\n{} {name}", self.t("已安装", "Installed")));
        }
        if !running && !self.sources.editing && installed.is_some() {
            v = v.confirm(
                "component.uninstall",
                self.t("卸载内核 · 保留数据", "Remove Core · keep data"),
            );
        }
        if self.sources.editing {
            return v;
        }
        v.0.body.push_str(&format!(
            "\n{} {} · {}\n{}",
            self.t("目标", "Target"),
            source.version,
            source.repository,
            if source.url.is_empty() {
                "GitHub Releases"
            } else {
                &source.url
            }
        ));
        if !source.digest.is_empty() {
            v.0.body.push_str(&format!("\nSHA-256 {}", source.digest));
        }
        v = v
            .action(
                "source.edit",
                self.t("版本与下载来源", "Version & download source"),
            )
            .confirm(
                "component.check",
                self.t("检查仓库更新", "Check GitHub releases"),
            );
        if !running && installed != Some(source.version.as_str()) {
            let (id, label) = if installed.is_some() {
                ("component.update", self.t("切换至", "Switch to"))
            } else {
                ("component.install", self.t("安装内核", "Install Core"))
            };
            v = v.confirm(id, format!("{label} {}", source.version));
        }
        v
    }

    // A field edit changes only the draft. Reuse the live board instead of
    // rehashing the server and refetching projects/devices on every submission.
    pub fn source_feedback(&self, message: &str) -> Option<View> {
        let mut board = self.last_board.clone()?;
        let section = board
            .1
            .dashboard
            .as_mut()?
            .sections
            .iter_mut()
            .find(|s| s.items.iter().any(|k| k == "source.save"))?;
        let editor = self.source_editor();
        section.body = editor.0.body;
        for new in editor.1.controls {
            if let crate::sdk::Control::Input {
                id, placeholder, ..
            } = new
                && let Some(crate::sdk::Control::Input {
                    placeholder: old, ..
                }) = board
                    .1
                    .controls
                    .iter_mut()
                    .find(|c| matches!(c,crate::sdk::Control::Input{id:k,..} if *k==id))
            {
                *old = placeholder;
            }
        }
        board.0.body = clean(message, 280);
        Some(board)
    }

    pub fn source_editor(&self) -> View {
        let s = &self.sources.draft;
        let help = if self.sources.invalid {
            self.t(
                "来源文件异常，重新保存前不允许下载。",
                "Invalid source file. Save again to allow downloads.",
            )
        } else {
            self.t("按顺序提交各字段。来源留空使用仓库。自编译请用独立版本及可信 ZIP 校验值。非 GitHub 直链不走宿主代理。","Submit in order. Omit the URL to use the repository. Forks require a distinct version and trusted ZIP digest. Non-GitHub links bypass host proxy.")
        };
        let body = format!(
            "{help}\n{} · {}\n{}\nSHA-256 {}",
            s.repository,
            s.version,
            if s.url.is_empty() {
                "GitHub Releases"
            } else {
                &s.url
            },
            if s.digest.is_empty() && s.version != crate::local::deployment::CURRENT {
                "—"
            } else {
                s.hash()
            }
        );
        let url = clean(&s.url, 110);
        View::new(self.t("版本与下载来源", "Version & download source"), body)
            .input(
                "source.repo",
                self.t("GitHub 仓库", "GitHub repository"),
                &s.repository,
            )
            .input(
                "source.version",
                self.t("目标版本", "Target version"),
                &s.version,
            )
            .input(
                "source.url",
                self.t("本机 ZIP 路径或 HTTPS 直链", "Local ZIP path or HTTPS link"),
                if s.url.is_empty() {
                    "https://…/core.zip"
                } else {
                    &url
                },
            )
            .input(
                "source.sha",
                "ZIP SHA-256",
                if s.digest.is_empty() {
                    "SHA-256"
                } else {
                    &s.digest
                },
            )
            .action(
                "source.auto",
                self.t("清除路径和校验值", "Clear path & digest"),
            )
            .action("source.reset", self.t("恢复官方默认", "Reset to official"))
            .action("source.save", self.t("保存来源", "Save source"))
            .action("source.cancel", self.t("取消", "Cancel"))
    }
}

#[test]
fn changing_source_requires_saving_and_revalidating_the_digest() -> Result<()> {
    let mut app = App::default();
    let state = &mut app.sources;
    state.edit("source.edit", None)?;
    state.edit(
        "source.repo",
        Some("https://github.com/GAMPA228/tapcode.git"),
    )?;
    state.edit("source.version", Some("pre-0.0.4-gpui.1"))?;
    state.edit("source.sha", Some(&"1".repeat(64)))?;
    state.draft.validate()?;
    state.edit("source.version", Some("v2"))?;
    assert!(state.draft.validate().is_err());
    state.edit("source.cancel", None)?;
    assert_eq!(state.active, Source::default());
    Ok(())
}
