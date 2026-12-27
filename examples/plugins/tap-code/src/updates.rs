//! The update feed is independent of the last installation file.
use crate::{
    App, Client, View, clean,
    local::{
        self,
        deployment::{
            Source, Switch,
            catalog::{self, FORK, OFFICIAL, Offer},
        },
    },
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    cmp::Ordering,
    io,
    path::Path,
    time::{Duration, Instant},
};

const CHANNEL: &str = "core-channel.txt";

#[derive(Default)]
pub(crate) struct Updates {
    repo: String,
    releases: Option<Vec<Offer>>,
    selected: usize,
    error: Option<String>,
    hint: Option<(Instant, String)>,
    pub switch: Option<Switch>,
    pub rollback: bool,
    pub stage: bool,
    pub previous: Option<Switch>,
    pub staged: Option<Switch>,
    custom: bool,
    pub target: Option<Source>,
}

fn default_repo<'a>(installed: Option<&str>, s: &'a Source) -> &'a str {
    if s.repository != OFFICIAL {
        return &s.repository;
    }
    if installed.unwrap_or(&s.version).contains("-fardock.") {
        FORK
    } else {
        OFFICIAL
    }
}

impl Updates {
    pub fn load(source: &Source) -> Self {
        let installed = local::installation();
        let repo = local::deployment::locked(Path::new(CHANNEL), 100)
            .ok()
            .and_then(|f| io::read_to_string(f).ok())
            .filter(|s| Source::valid_repository(s))
            .unwrap_or_else(|| default_repo(installed.as_deref(), source).to_owned());
        Self {
            repo,
            previous: Switch::previous(),
            staged: Switch::staged(),
            ..Default::default()
        }
    }
    pub fn short(&self) -> bool {
        self.releases.is_none() && self.error.is_none() && self.switch.is_none()
    }

    pub fn repo(&self) -> &str {
        if self.repo.is_empty() {
            OFFICIAL
        } else {
            &self.repo
        }
    }

    fn choose(&mut self, repo: &str) -> Result<()> {
        ensure!(
            Source::valid_repository(repo),
            "请输入 owner/repo / Expected owner/repo"
        );
        let file = tempfile::NamedTempFile::new_in(".")?;
        std::io::Write::write_all(&mut file.as_file(), repo.as_bytes())?;
        file.persist(CHANNEL)?;
        self.repo = repo.to_owned();
        self.clear();
        Ok(())
    }

    pub fn clear(&mut self) {
        self.custom = false;
        self.selected = 0;
        self.error = None;
        self.releases = None;
        self.hint = None;
        self.target = None;
        self.switch = None;
        self.rollback = false;
    }

    pub fn finish_check(&mut self, result: Result<Vec<Offer>>) -> String {
        self.releases = None;
        self.selected = 0;
        self.target = None;
        self.error = None;
        match result {
            Ok(list) => {
                let label = list.first().map_or_else(
                    || "此来源暂无 Windows x64 内核包 / No Windows x64 releases".into(),
                    |o| format!("GitHub {} · {}", o.version, self.repo()),
                );
                self.releases = Some(list);
                label
            }
            Err(e) => {
                let msg = clean(&e.to_string(), 170);
                self.error = Some(msg.clone());
                msg
            }
        }
    }

    fn offer(&self) -> Option<&Offer> {
        self.releases.as_ref()?.get(self.selected)
    }

    // Read only the service's own cached summary. Do not bypass the host proxy
    // or turn a panel poll into consent to fetch a release.
    pub fn summary(&mut self, client: &Client) {
        if self.releases.is_some()
            || self.error.is_some()
            || self
                .hint
                .as_ref()
                .is_some_and(|(time, _)| time.elapsed() < Duration::from_secs(3600))
        {
            return;
        }
        let hint = client.get("/system/update/summary").ok().and_then(|v| {
            let repo = if v["channel"] == "dev" {
                v["dev"]["repo"].as_str()?
            } else {
                OFFICIAL
            };
            let version = v["latest"]["version"].as_str()?;
            (v["available"] == true
                && v["latest"]["newer"] == true
                && repo.eq_ignore_ascii_case(self.repo())
                && super::local::deployment::valid_version(version))
            .then(|| version.to_owned())
        });
        self.hint = Some((Instant::now(), hint.unwrap_or_default()));
    }
}

impl App {
    pub fn package_done(&mut self, result: Result<String>) -> Result<View> {
        let msg = result?;
        self.updates.target = None;
        self.updates.previous = Switch::previous();
        self.updates.staged = Switch::staged();
        if let Some(staged) = &self.updates.staged
            && self.updates.stage
        {
            self.updates.switch = Some(staged.clone());
        }
        self.updates.rollback = false;
        self.notice(&msg)
    }

    pub(crate) fn update_action(&mut self, id: &str, text: Option<&str>) -> Result<View> {
        let u = &mut self.updates;
        let message = match id {
            "feed.channel" => {
                match text {
                    Some("official") => u.choose(OFFICIAL)?,
                    Some("fork") => u.choose(FORK)?,
                    Some("custom") => {
                        u.target = None;
                        u.custom = true;
                        return self.notice(self.t(
                            "请输入公开 GitHub 仓库。",
                            "Enter a public GitHub repository.",
                        ));
                    }
                    _ => bail!("Invalid channel"),
                }
                self.t(
                    "已切换更新来源，未更改手动安装设置。",
                    "Update source changed. Manual installation settings unchanged.",
                )
            }
            "feed.ready" => {
                let plan = u
                    .staged
                    .clone()
                    .filter(Switch::ready)
                    .context("暂存版本已变化 / Staged release changed")?;
                u.target = None;
                u.switch = Some(plan);
                u.rollback = false;
                self.t("确认后才会切换版本。", "Confirm to switch versions.")
            }
            "feed.repo" => {
                let repo = text.context("Missing repo")?.trim().trim_end_matches('/');
                u.choose(
                    repo.strip_prefix("https://github.com/")
                        .unwrap_or(repo)
                        .trim_end_matches(".git"),
                )?;
                self.t("已保存更新仓库。", "Update repository saved.")
            }
            "feed.version" => {
                let i = text.context("Missing choice")?.parse::<usize>()?;
                ensure!(
                    u.releases.as_ref().is_some_and(|list| i < list.len()),
                    "Invalid choice"
                );
                u.selected = i;
                u.target = None;
                self.t("请核对版本和摘要。", "Review version and digest.")
            }
            "feed.select" => {
                u.target = Some(
                    u.offer()
                        .and_then(|o| o.source.clone())
                        .context("Missing verified target")?,
                );
                self.t(
                    "已选定本次目标，确认后才下载安装。",
                    "Selected for this operation only. Confirm to download.",
                )
            }
            "feed.close" => {
                u.clear();
                return self.handle("home", None);
            }
            "feed.cancel" => {
                u.custom = false;
                u.target = None;
                u.switch = None;
                u.rollback = false;
                self.t(
                    "已取消选择，未切换版本。",
                    "Selection cleared. Version unchanged.",
                )
            }
            "feed.back" => {
                let back = u
                    .previous
                    .clone()
                    .filter(|p| p.ready())
                    .context("旧版不可用 / Previous version unavailable")?;
                u.target = None;
                u.switch = Some(back);
                u.rollback = true;
                self.t("请确认要回退的版本。", "Confirm the rollback target.")
            }
            _ => bail!("Unknown update action"),
        };
        self.notice(message)
    }

    pub fn update_card(&self, installed: Option<&str>, running: bool, connected: bool) -> View {
        let u = &self.updates;
        let t = |zh, en| self.t(zh, en);
        let mut card = View::new(t("内核更新", "Core updates"), "");
        if let Some(plan) = &u.switch {
            card.0.body = format!(
                "{} → {}\n{}",
                plan.from,
                plan.to,
                t(
                    "切换前将再次检查会话和安装文件。",
                    "Sessions and files will be rechecked."
                )
            );
            if running && connected {
                card = card.confirm(
                    "component.restart",
                    format!(
                        "{} {}",
                        if u.rollback {
                            t("重启并回退至", "Restart and revert to")
                        } else {
                            t("重启并应用", "Restart and apply")
                        },
                        plan.to
                    ),
                );
            } else if running {
                card.0.body.push_str(t(
                    "\n需先连接本机内核，或停止后切换。",
                    "\nConnect to local Core or stop it before switching.",
                ));
            } else {
                card = card.confirm(
                    "component.update",
                    format!("{} {}", t("切换至", "Switch to"), plan.to),
                );
            }
            return card.action("feed.cancel", t("取消切换", "Cancel switch"));
        }
        let repo = u.repo();
        if u.custom {
            return card
                .input("feed.repo", t("公开仓库", "Public repo"), "owner/repo")
                .action("feed.cancel", t("取消", "Cancel"));
        }
        let choices = vec![
            ("fork".into(), t("自维护版", "Maintained fork").into()),
            ("official".into(), t("官方版", "Official").into()),
            (
                "custom".into(),
                t("自定义仓库…", "Custom repository…").into(),
            ),
        ];
        let selected = match repo {
            FORK => "fork",
            OFFICIAL => "official",
            _ => "custom",
        };
        if let Some(plan) = &u.staged
            && installed == Some(plan.from.as_str())
        {
            card = card.action(
                "feed.ready",
                format!("{} {}", t("应用已暂存版本", "Apply staged"), plan.to),
            );
        }
        if !u.short() || selected == "custom" || !self.rows {
            card.0.body = format!("GitHub · {repo}");
        }
        card = card
            .choice(
                "feed.channel",
                t("更新来源", "Update source"),
                selected,
                choices,
            )
            .confirm("component.check", t("检查更新", "Check updates"));
        if self.rows
            && let Some(crate::sdk::Control::Choice { options, .. }) = card.1.controls.last_mut()
        {
            for option in options {
                option.detail = match option.value.as_str() {
                    "fork" => Some(FORK.into()),
                    "official" => Some(OFFICIAL.into()),
                    _ => None,
                };
            }
        }
        if let Some(err) = &u.error {
            card.0.body.push_str(&format!(
                "\n{}: {err}",
                t("检查失败，可重试", "Check failed, retry")
            ));
        } else if let Some(list) = &u.releases {
            if list.is_empty() {
                card.0.body.push_str(t(
                    "\n最近 20 条发布中没有 Windows x64 内核包。",
                    "\nNo Windows x64 Core in the latest 20 releases.",
                ));
            } else if let Some(o) = u.offer() {
                let status = match installed {
                    None => t("可安装", "Available"),
                    Some(v) => match catalog::compare(&o.version, v) {
                        Some(Ordering::Equal) => t("已安装此版本", "Already installed"),
                        Some(Ordering::Greater) => t("有新版本", "Update available"),
                        Some(Ordering::Less) => t("较旧版本 · 降级", "Older version · downgrade"),
                        None => t(
                            "不同版本线或修订 · 不是自动升级",
                            "Different build · manual switch",
                        ),
                    },
                };
                let size = o
                    .size
                    .map(|n| format!(" · {:.1} MiB", n as f64 / 1048576.))
                    .unwrap_or_default();
                card.0
                    .body
                    .push_str(&format!("\n{status} · {}{size}", o.version));
                if let Some(source) = o
                    .source
                    .as_ref()
                    .filter(|_| installed != Some(o.version.as_str()))
                {
                    card.0.body.push_str(&format!(
                        "\nSHA-256 {}\n{}",
                        source.hash(),
                        t(
                            "请另行核对可信摘要；仓库信息不是签名。",
                            "Compare independently. Metadata is not a signature."
                        )
                    ));
                    if u.target.is_none() {
                        card = card.confirm(
                            "feed.select",
                            format!("{} {}", t("已核对，选用", "Verified, select"), o.version),
                        );
                    }
                } else if o.source.is_none() && installed != Some(o.version.as_str()) {
                    card.0.body.push_str(t(
                        "\n无有效摘要或不兼容，不能直接安装。",
                        "\nNo valid checksum or incompatible build.",
                    ));
                }
                if !o.notes.is_empty() {
                    card.0.body.push_str(&format!("\n{}", o.notes));
                }
                if list.len() > 1 {
                    card = card.choice(
                        "feed.version",
                        t("可用版本", "Releases"),
                        &u.selected.to_string(),
                        list.iter()
                            .enumerate()
                            .map(|(i, x)| (i.to_string(), x.version.clone()))
                            .collect(),
                    );
                }
            }
        } else if let Some((_, hint)) = &u.hint
            && !hint.is_empty()
        {
            card.0.body.push_str(&format!(
                "\n{} {hint}",
                t("内核报告有新版本", "Core reports an update")
            ));
        }
        if let Some(target) = &u.target {
            if installed != Some(target.version.as_str())
                && !(running && installed.is_none())
                && !u
                    .staged
                    .as_ref()
                    .is_some_and(|s| s.to == target.version && Some(s.from.as_str()) == installed)
            {
                card = self.install_action(card, installed, running, target);
            }
            card = card.action("feed.cancel", t("取消选用", "Clear selection"));
        }
        if !u.short() && u.target.is_none() {
            card = card.action("feed.close", t("收起结果", "Hide results"));
        }
        if let Some(back) = &u.previous
            && Some(back.from.as_str()) == installed
        {
            card = card.action(
                "feed.back",
                t("回退至上一版本", "Revert to previous version"),
            );
        }
        card
    }
}

#[test]
fn update_source_is_compact_but_the_picker_and_results_identify_the_repository() {
    let mut app = App {
        rows: true,
        ..App::default()
    };
    app.updates.repo = FORK.into();
    let card = app.update_card(None, false, false);
    assert!(card.0.body.is_empty());
    let crate::sdk::Control::Choice {
        selected,
        label,
        options,
        ..
    } = &card.1.controls[0]
    else {
        panic!()
    };
    assert_eq!(label, "更新来源");
    assert_eq!(selected, "fork");
    assert_eq!(options[0].label, "自维护版");
    assert_eq!(options[0].detail.as_deref(), Some(FORK));
    assert_eq!(options[1].detail.as_deref(), Some(OFFICIAL));
    app.updates.error = Some("offline".into());
    let failed = app.update_card(None, false, false);
    assert!(failed.0.body.contains(FORK));
    assert!(failed.0.actions.iter().any(|a| a.id == "feed.close"));
    app.updates.clear();
    app.rows = false;
    let legacy = app.update_card(None, false, false);
    assert!(legacy.0.body.contains(FORK));
    let crate::sdk::Control::Choice { options, .. } = &legacy.1.controls[0] else {
        panic!()
    };
    assert!(options.iter().all(|o| o.detail.is_none()));
}
