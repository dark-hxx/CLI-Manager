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
    mode: Mode,
    matched: bool,
}

#[derive(Default, PartialEq, Clone, Copy)]
enum Mode {
    #[default]
    GitHub,
    Local,
    Https,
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
        if matches!(action, "source.edit" | "source.local") {
            self.draft = self.active.clone();
            self.mode = if self.draft.url.is_empty() {
                Mode::GitHub
            } else if self.draft.local_zip()?.is_some() {
                Mode::Local
            } else {
                Mode::Https
            };
            self.matched = false;
            self.editing = true;
            if action == "source.local" {
                self.mode = Mode::Local;
                self.draft.url.clear();
                self.draft.digest.clear();
            }
            return Ok((
                "保存后仍需确认安装。",
                "Saving does not install the package.",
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
                match self.mode {
                    Mode::Local => {
                        ensure!(
                            !self.draft.digest.is_empty(),
                            "请先选择 ZIP / Choose a ZIP first"
                        );
                        let mut check = self.draft.clone();
                        let matched = check.preview_zip()?;
                        ensure!(
                            check == self.draft && (!self.matched || matched),
                            "安装包信息已变化，请重新选择 / Archive changed. Select it again."
                        );
                    }
                    Mode::Https => ensure!(
                        self.draft.url.starts_with("https://"),
                        "请填写 HTTPS 直链 / Enter an HTTPS URL"
                    ),
                    Mode::GitHub => ensure!(self.draft.url.is_empty(), "Invalid GitHub source"),
                }
                self.draft.save(&Path::new(".").join(SETTINGS))?;
                self.active = self.draft.clone();
                self.invalid = false;
                self.editing = false;
                return Ok((
                    "来源已保存，未下载或安装。",
                    "Source saved. Nothing downloaded or installed.",
                ));
            }
            "source.reset" => {
                self.mode = Mode::GitHub;
                self.draft = Source::default();
            }
            "source.mode" => {
                let mode = match text {
                    Some("github") => Mode::GitHub,
                    Some("local") => Mode::Local,
                    Some("https") => Mode::Https,
                    _ => bail!("Unknown source"),
                };
                if self.mode != mode {
                    self.mode = mode;
                    self.draft.url.clear();
                    self.draft.digest.clear();
                    self.matched = false;
                }
            }
            "source.zip" => {
                let mut candidate = self.draft.clone();
                candidate.url = text.context("Missing path")?.to_owned();
                candidate.digest = if candidate.url == self.active.url {
                    self.active.digest.clone()
                } else {
                    String::new()
                };
                self.matched = match candidate.preview_zip() {
                    Ok(matched) => matched,
                    Err(error) => {
                        // A rejected selection must not leave a Save button for
                        // a different package under the same preview.
                        self.mode = Mode::Local;
                        self.draft.url.clear();
                        self.draft.digest.clear();
                        return Err(error);
                    }
                };
                self.mode = Mode::Local;
                self.draft = candidate;
                return Ok((
                    "已读取内核包，请核对来源和摘要后保存。",
                    "Review the archive source and hash before saving.",
                ));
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
                            draft.digest.clear();
                        }
                    }
                    "source.url" => {
                        ensure!(
                            s.starts_with("https://"),
                            "请输入 HTTPS 直链 / Enter an HTTPS URL"
                        );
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
            "草稿未保存 · 取消可恢复原来的来源。",
            "Unsaved · Cancel to restore the saved source.",
        ))
    }
}

impl App {
    pub fn package_controls(&self, mut v: View, installed: Option<&str>, running: bool) -> View {
        let source = &self.sources.active;
        if self.sources.editing || self.updates.switch.is_some() {
            return v;
        }
        v = v
            .action(
                "source.local",
                self.t("从本地安装包安装", "Install from local ZIP"),
            )
            .action(
                "source.edit",
                self.t("手动安装指定版本", "Install a specific version"),
            );
        let pending = self
            .updates
            .staged
            .as_ref()
            .is_some_and(|p| p.to == source.version);
        let previous = self
            .updates
            .previous
            .as_ref()
            .is_some_and(|s| Some(s.from.as_str()) == installed && s.to == source.version);
        let default_on_fork = *source == Source::default()
            && installed.is_some_and(|v| v.contains("-fardock.") || v.starts_with("dev-"));
        if self.updates.target.is_none()
            && self.updates.manual
            && !self.updates.browsing()
            && !pending
            && !previous
            && !default_on_fork
            && installed != Some(source.version.as_str())
        {
            let name = if source.local_zip().ok().flatten().is_some() {
                self.t("本机 ZIP", "Local ZIP")
            } else if source.url.is_empty() || source.url.starts_with("https://github.com/") {
                &source.repository
            } else {
                "HTTPS"
            };
            v.0.body.push_str(&format!(
                "\n{} {} · {name}",
                self.t("目标", "Target"),
                source.version
            ));
            v = self.install_action(v, installed, running, source);
        }
        if !running && installed.is_some() {
            v = v.confirm("component.uninstall", self.t("卸载内核", "Uninstall Core"));
        }
        v
    }

    pub fn install_action(
        &self,
        v: View,
        installed: Option<&str>,
        running: bool,
        source: &Source,
    ) -> View {
        let (id, label) = match (installed, running) {
            (None, false) => ("component.install", self.t("安装内核", "Install Core")),
            (Some(_), false) => ("component.update", self.t("切换至", "Switch to")),
            (Some(_), true) => (
                "component.install",
                self.t("校验并暂存 · 不重启", "Stage · no restart"),
            ),
            _ => return v,
        };
        v.confirm(id, format!("{label} {}", source.version))
    }

    // A field edit changes only the draft. Reuse the live board instead of
    // rehashing the server and refetching projects/devices on every submission.
    pub fn source_feedback(&self, message: &str) -> Option<View> {
        let mut board = self.last_board.clone()?;
        let sections = &mut board.1.dashboard.as_mut()?.sections;
        let at = sections
            .iter()
            .position(|s| s.items.iter().any(|k| k == "source.cancel"))?;
        let old = sections.remove(at);
        board.0.actions.retain(|a| !old.items.contains(&a.id));
        board.1.controls.retain(|c| match c {
            crate::sdk::Control::Input { id, .. }
            | crate::sdk::Control::Path { id, .. }
            | crate::sdk::Control::Choice { id, .. } => !old.items.contains(id),
            _ => true,
        });
        board.append(old.side, self.source_editor());
        board.1.dashboard.as_mut()?.sections[at..].rotate_right(1);
        board.0.body = clean(message, 280);
        Some(board)
    }

    pub fn source_editor(&self) -> View {
        let s = &self.sources.draft;
        let mode = self.sources.mode;
        let mut view = View::new(self.t("版本与下载来源", "Version & download source"), "").choice(
            "source.mode",
            self.t("安装来源", "Source"),
            match mode {
                Mode::GitHub => "github",
                Mode::Local => "local",
                Mode::Https => "https",
            },
            vec![
                ("github".into(), "GitHub Releases".into()),
                ("local".into(), self.t("本地安装", "Local ZIP").into()),
                ("https".into(), self.t("自定义地址", "HTTPS URL").into()),
            ],
        );
        if mode == Mode::Local {
            view = view.path(
                "source.zip",
                self.t("本地安装包", "Local archive"),
                Some("zip"),
            );
            if s.url.is_empty() || s.digest.is_empty() {
                view.0.body = self
                    .t(
                        "选择 Windows x64 内核 ZIP，自动读取版本并计算摘要。",
                        "Choose a Windows x64 Core ZIP to read the version and checksum.",
                    )
                    .into();
            } else {
                let status = if self.sources.matched {
                    self.t(
                        "同名 .sha256 匹配，不代表发布者身份。",
                        "Companion .sha256 matches; publisher not verified.",
                    )
                } else {
                    self.t(
                        "已计算摘要，未验证发布者。",
                        "Checksum computed; publisher not verified.",
                    )
                };
                view.0.body = format!(
                    "{} {}\n{}\n{}\nSHA-256 {}\n{}",
                    self.t("目标版本", "Target"),
                    s.version,
                    s.url,
                    status,
                    s.digest,
                    self.t(
                        "请与可信来源核对摘要，保存不会安装。",
                        "Compare with a trusted digest. Saving does not install."
                    )
                );
                view = view.confirm(
                    "source.save",
                    self.t(
                        "已核对 SHA-256，保存来源",
                        "I verified the SHA-256 · Save source",
                    ),
                );
            }
        } else {
            if mode == Mode::GitHub {
                view = view.input(
                    "source.repo",
                    self.t("GitHub 仓库", "Repository"),
                    &s.repository,
                );
            }
            view = view.input(
                "source.version",
                self.t("目标版本", "Target version"),
                &s.version,
            );
            if mode == Mode::Https {
                let url = clean(&s.url, 110);
                view = view.input(
                    "source.url",
                    self.t("HTTPS 直链", "HTTPS URL"),
                    if s.url.is_empty() {
                        "https://…/core.zip"
                    } else {
                        &url
                    },
                );
            }
            view.0.body = self.t("自编译包请使用独立版本和可信摘要。更改版本后需重新核对摘要。","Forks need a distinct version and trusted digest. Verify again after changing version.").into();
            if mode == Mode::Https {
                view.0.body.push_str(self.t(
                    "\n非 GitHub 直链不走宿主代理。",
                    "\nNon-GitHub links bypass the host proxy.",
                ));
            }
            if s.version == crate::local::deployment::CURRENT {
                view.0.body.push_str(self.t(
                    "\n官方版本使用内置摘要。",
                    "\nOfficial release uses its pinned hash.",
                ));
            } else {
                view = view.input(
                    "source.sha",
                    "ZIP SHA-256",
                    if s.digest.is_empty() {
                        "SHA-256"
                    } else {
                        &s.digest
                    },
                );
            }
            view = view.action("source.save", self.t("保存来源", "Save source"));
        }
        if self.sources.invalid {
            view.0.body.insert_str(
                0,
                self.t(
                    "原来源无效，请重新保存。\n",
                    "Invalid saved source. Save again.\n",
                ),
            );
        }
        view.action(
            "source.reset",
            self.t("使用官方固定版本", "Use pinned official version"),
        )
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
