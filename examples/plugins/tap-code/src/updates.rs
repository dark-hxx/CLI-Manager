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
    settings: bool,
    details: bool,
    pub manual: bool,
    pub idle: bool,
    pub pending_restart: Option<Switch>,
    pub offered_from: Option<String>,
    automatic_target: bool,
    pub target: Option<Source>,
}

fn default_repo<'a>(installed: Option<&str>, s: &'a Source, saved: bool) -> &'a str {
    if s.repository != OFFICIAL {
        return &s.repository;
    }
    if (installed.is_none() && !saved) || installed.unwrap_or(&s.version).contains("-fardock.") {
        FORK
    } else {
        OFFICIAL
    }
}

impl Updates {
    pub fn browsing(&self) -> bool {
        self.custom || self.settings || self.releases.is_some() || self.error.is_some()
    }
    pub fn load(source: &Source) -> Self {
        let installed = local::installation();
        let repo = local::deployment::locked(Path::new(CHANNEL), 100)
            .ok()
            .and_then(|f| io::read_to_string(f).ok())
            .filter(|s| Source::valid_repository(s))
            .unwrap_or_else(|| {
                let saved = Path::new(local::deployment::SETTINGS).exists();
                default_repo(installed.as_deref(), source, saved).to_owned()
            });
        Self {
            repo,
            previous: Switch::previous(),
            staged: Switch::staged(),
            ..Default::default()
        }
    }
    // A different channel or a hash is not an ordered upgrade.
    fn recommended(&self, installed: Option<&str>) -> bool {
        let Some(o) = self.offer() else { return false };
        matches!(self.repo(), FORK | OFFICIAL)
            && self.selected == 0
            && o.source.is_some()
            && installed.is_none_or(|old| {
                let line = |v: &str| (v.starts_with("dev-"), v.starts_with("pre-"));
                line(&o.version) == line(old)
                    && catalog::compare(&o.version, old) == Some(Ordering::Greater)
            })
    }

    pub fn upgrade_plan(&self, installed: &str) -> Result<Switch> {
        ensure!(
            self.offered_from.as_deref() == Some(installed)
                && self.idle
                && self.stage
                && self.recommended(Some(installed)),
            "请刷新更新状态 / Refresh update status"
        );
        let source = self.target.as_ref().context("No target")?;
        ensure!(
            self.offer().and_then(|o| o.source.as_ref()) == Some(source),
            "Release changed"
        );
        Ok(Switch::new(installed, &source.version, source.hash()))
    }

    pub fn repo(&self) -> &str {
        if self.repo.is_empty() {
            FORK
        } else {
            &self.repo
        }
    }

    fn channel_file(repo: &str, dir: &Path) -> Result<tempfile::NamedTempFile> {
        ensure!(
            Source::valid_repository(repo),
            "请输入 owner/repo / Expected owner/repo"
        );
        let file = tempfile::NamedTempFile::new_in(dir)?;
        std::io::Write::write_all(&mut file.as_file(), repo.as_bytes())?;
        Ok(file)
    }

    // A version like dev-X.Y.Z cannot identify its repository on the next open.
    // Never replace a channel the user chose during installation.
    pub fn remember_install(&self, dir: &Path) -> Result<()> {
        let Some(source) = &self.target else {
            return Ok(());
        };
        let path = dir.join(CHANNEL);
        if !path.try_exists()? {
            Self::channel_file(&source.repository, dir)?.persist_noclobber(path)?;
        }
        Ok(())
    }

    fn choose(&mut self, repo: &str) -> Result<()> {
        Self::channel_file(repo, Path::new("."))?.persist(CHANNEL)?;
        self.repo = repo.to_owned();
        self.clear();
        Ok(())
    }

    pub fn clear(&mut self) {
        self.custom = false;
        self.settings = false;
        self.offered_from = None;
        self.automatic_target = false;
        self.details = false;
        self.manual = false;
        self.selected = 0;
        self.error = None;
        self.releases = None;
        self.hint = None;
        self.target = None;
        self.switch = None;
        self.rollback = false;
    }

    pub fn finish_check(&mut self, result: Result<Vec<Offer>>) -> String {
        self.clear();
        match result {
            Ok(list) => {
                let label = list.first().map_or_else(
                    || {
                        "此来源暂无可用的 Windows x64 内核包 / No usable Windows x64 releases"
                            .into()
                    },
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
    pub fn after_download(&mut self, expected: Switch) -> Result<crate::Reply> {
        let plan = Switch::staged()
            .filter(|p| p == &expected)
            .context("下载目标已变化，未重启 / Download changed; not restarted")?;
        self.updates.staged = Some(plan.clone());
        let c = Client::load()?.context("请重新连接后应用 / Reconnect to apply")?;
        ensure!(
            self.detected.as_ref().is_some_and(|v| v.base == c.base),
            "连接已变化，未重启 / Connection changed; not restarted"
        );
        let rows = c.get("/sessions")?;
        ensure!(
            crate::lan::restart_impact(&rows)? == (0, 0),
            "已下载。检测到新会话，请稍后应用。 / Downloaded. Sessions started; apply later."
        );
        self.updates.switch = Some(plan);
        self.service_request("component.restart")
    }

    pub fn package_done(&mut self, result: Result<String>) -> Result<View> {
        let msg = result?;
        self.updates.clear();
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
            "feed.settings" => {
                u.settings = true;
                u.target = None;
                return self.handle("home", None);
            }
            "feed.details" => {
                u.details = !u.details;
                return self.handle("home", None);
            }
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
                u.details = true;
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
                u.settings = false;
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

    pub fn update_card(&mut self, installed: Option<&str>, running: bool, connected: bool) -> View {
        let en = self.english;
        self.updates.offered_from = None;
        if std::mem::take(&mut self.updates.automatic_target) {
            self.updates.target = None;
        }
        let t = |zh: &'static str, en_text: &'static str| if en { en_text } else { zh };
        let u = &mut self.updates;
        let mut card = View::new(t("内核更新", "Core updates"), "");
        if u.custom {
            return card
                .input("feed.repo", t("公开仓库", "Public repo"), "owner/repo")
                .action("feed.cancel", t("取消", "Cancel"));
        }
        let repo = u.repo().to_owned();
        let (selected, channel) = match repo.as_str() {
            FORK => ("fork", t("自维护版", "Maintained fork")),
            OFFICIAL => ("official", t("官方版", "Official")),
            _ => ("custom", repo.as_str()),
        };
        if u.settings {
            let mut picker = card
                .choice(
                    "feed.channel",
                    t("更新来源", "Update source"),
                    selected,
                    vec![
                        ("fork".into(), t("自维护版", "Maintained fork").into()),
                        ("official".into(), t("官方版", "Official").into()),
                        (
                            "custom".into(),
                            t("自定义仓库…", "Custom repository…").into(),
                        ),
                    ],
                )
                .action("feed.cancel", t("返回", "Back"));
            picker.0.body = format!("GitHub · {repo}");
            if self.rows
                && let Some(crate::sdk::Control::Choice { options, .. }) =
                    picker.1.controls.last_mut()
            {
                options[0].detail = Some(FORK.into());
                options[1].detail = Some(OFFICIAL.into());
            }
            return picker;
        }
        if let Some(plan) = &u.switch {
            card.0.body = format!("{} → {}", plan.from, plan.to);
            if running && connected {
                card = card.confirm(
                    "component.restart",
                    if u.rollback {
                        t("重启并回退", "Restart and revert")
                    } else {
                        t("重启并应用", "Restart and apply")
                    },
                );
            } else if !running {
                card = card.confirm("component.update", t("应用版本", "Apply version"));
            } else {
                card.0.body.push_str(t(
                    "\n连接本机内核后再应用。",
                    "\nConnect to local Core to apply.",
                ));
            }
            return card.action("feed.cancel", t("稍后", "Later"));
        }
        let first_install = installed.is_none() && !running;
        let check_label = if u.error.is_some() || u.releases.as_ref().is_some_and(Vec::is_empty) {
            t("重试", "Retry")
        } else if first_install {
            t("检测最新版本", "Check latest version")
        } else {
            t("检查更新", "Check updates")
        };
        card = card
            .confirm("component.check", check_label)
            .action("feed.settings", t("更改更新来源", "Update source"));
        if self.rows {
            let source = if first_install && channel != repo {
                format!("{channel} · {repo}")
            } else {
                channel.to_owned()
            };
            card.info(t("更新来源", "Update source"), source, false);
        } else {
            card.0.body = format!("GitHub · {repo}");
        }
        if let Some(back) = &u.previous
            && Some(back.from.as_str()) == installed
        {
            card = card.action(
                "feed.back",
                t("回退至上一版本", "Revert to previous version"),
            );
        }
        if let Some(plan) = u
            .staged
            .as_ref()
            .filter(|p| Some(p.from.as_str()) == installed)
        {
            card.0
                .body
                .push_str(&format!("\n{} {}", t("已下载", "Downloaded"), plan.to));
            card = card.action("feed.ready", t("应用已下载版本", "Apply download"));
        }
        if let Some(err) = &u.error {
            card.0.body.push_str(&format!(
                "\n{} · {repo}: {err}",
                t("检查失败", "Check failed")
            ));
        } else if let Some(o) = u.offer().cloned() {
            let regular = u.recommended(installed);
            let same = installed == Some(o.version.as_str());
            let staged = u
                .staged
                .as_ref()
                .is_some_and(|p| Some(p.from.as_str()) == installed && p.to == o.version);
            let status = if same && u.selected != 0 {
                t("已安装此版本", "Already installed")
            } else if same {
                t("已是最新版本", "Up to date")
            } else if installed.is_none() {
                t("可安装", "Available")
            } else if regular {
                t("发现新版本", "Update available")
            } else if installed
                .is_some_and(|v| catalog::compare(&o.version, v) == Some(Ordering::Less))
            {
                t("较旧版本 · 降级", "Older version · downgrade")
            } else {
                t("手动切换版本", "Manual switch")
            };
            let size = o
                .size
                .map(|n| format!(" · {:.1} MiB", n as f64 / 1048576.))
                .unwrap_or_default();
            if !staged {
                card.0
                    .body
                    .push_str(&format!("\n{status} · GitHub {}{size}", o.version));
            }
            if u.details {
                if !o.notes.is_empty() {
                    card.0.body.push_str(&format!("\n{}", clean(&o.notes, 240)));
                }
                if let Some(list) = &u.releases
                    && list.len() > 1
                {
                    card = card.choice(
                        "feed.version",
                        t("指定版本", "Release"),
                        &u.selected.to_string(),
                        list.iter()
                            .enumerate()
                            .map(|(i, x)| (i.to_string(), x.version.clone()))
                            .collect(),
                    );
                }
            }
            let details_label = if u.details {
                t("收起详情", "Hide details")
            } else {
                t("更新内容与其他版本", "Notes and versions")
            };
            card = card.action("feed.details", details_label);
            if !same && !staged && !(running && installed.is_none()) {
                if let Some(source) = &o.source {
                    if u.details || !regular {
                        card.0.body.push_str(&format!(
                            "\n{repo} · SHA-256 {}\n{}",
                            source.hash(),
                            t(
                                "摘要不是签名，请核对来源。",
                                "Digest is not a signature. Verify the source."
                            )
                        ));
                    }
                    if regular {
                        u.target = Some(source.clone());
                        u.automatic_target = true;
                    } else if u.target.is_none() {
                        card = card.confirm("feed.select", t("核对并选用", "Review and select"));
                    }
                    if u.target.as_ref() == Some(source) {
                        let (id, label) = match (installed, running) {
                            (None, _) => ("component.install", t("安装内核", "Install Core")),
                            (Some(_), false) => ("component.update", t("立即更新", "Update now")),
                            (_, true) if regular && self.combined && connected && u.idle => {
                                u.offered_from = installed.map(str::to_owned);
                                ("component.upgrade", t("立即更新", "Update now"))
                            }
                            (_, true) => (
                                "component.install",
                                t("下载后稍后应用", "Download for later"),
                            ),
                        };
                        let label = if regular {
                            label.to_owned()
                        } else {
                            format!(
                                "{} {}",
                                if running {
                                    t("下载", "Download")
                                } else {
                                    t("安装", "Install")
                                },
                                o.version
                            )
                        };
                        card = card.confirm(id, label);
                        if !regular {
                            card = card.action("feed.cancel", t("取消选用", "Clear selection"));
                        }
                    }
                } else {
                    card.0.body.push_str(t(
                        "\n无有效摘要或版本不兼容，不能直接安装。",
                        "\nNo valid checksum or incompatible build.",
                    ));
                }
            }
        } else if u.releases.is_some() {
            card.0.body.push_str(t(
                "\n暂无可核验的 Windows x64 内核包。",
                "\nNo verifiable Windows x64 Core package.",
            ));
        } else if let Some((_, hint)) = &u.hint
            && !hint.is_empty()
        {
            card.0.body.push_str(&format!(
                "\n{} {hint}",
                t("内核报告有新版本", "Core reports an update")
            ));
        }
        if first_install && (u.error.is_some() || u.releases.as_ref().is_some_and(Vec::is_empty)) {
            card.0.body.push_str(t(
                "\n可重试，或在「⋯」更改来源、手动安装。",
                "\nRetry or use More to change source or install manually.",
            ));
        }
        if u.releases.is_some() || u.error.is_some() {
            card = card.action("feed.close", t("清除检查结果", "Clear results"));
        }
        card.0.body = card.0.body.trim().to_owned();
        card
    }
}

#[test]
fn first_install_checks_before_offering_a_verified_download() -> Result<()> {
    let mut app = App {
        rows: true,
        ..App::default()
    };
    assert_eq!(default_repo(None, &app.sources.active, false), FORK);
    assert_eq!(default_repo(None, &app.sources.active, true), OFFICIAL);
    assert_eq!(
        default_repo(Some("pre-0.0.4"), &app.sources.active, false),
        OFFICIAL
    );
    let has = |v: &View, id: &str| v.0.actions.iter().any(|a| a.id == id && a.confirm);
    let card = |app: &mut App| {
        let view = app.update_card(None, false, false);
        app.package_controls(view, None, false)
    };
    let initial = card(&mut app);
    assert!(has(&initial, "component.check") && !has(&initial, "component.install"));
    assert!(initial.0.actions.iter().any(|a| a.label == "检测最新版本"));
    assert!(!initial.0.body.contains(local::deployment::CURRENT));
    let release = |v: &str, digest: &str| {
        serde_json::json!({
            "draft": false, "tag_name": format!("core-{v}"),
            "assets": [{"name": format!("tap-code-kernel-{v}-windows-x64.zip"), "digest": digest}]
        })
    };
    let hash = "c".repeat(64);
    let digest = format!("sha256:{hash}");
    let rows = serde_json::json!([
        release("latest", &digest),
        release("dev-1.0.11", ""),
        release("dev-1.0.9", &digest),
        release("dev-1.0.10", &digest)
    ]);
    let offers = catalog::parse(&rows, FORK, true)?;
    assert_eq!(offers.len(), 2);
    app.updates.finish_check(Ok(offers.clone()));
    let ready = card(&mut app);
    assert!(has(&ready, "component.install") && !has(&ready, "feed.select"));
    assert!(ready.0.body.contains("dev-1.0.10"));
    let target = app.updates.target.as_ref().unwrap();
    assert_eq!(target.hash(), hash);
    assert_eq!(
        target.github_asset()?.unwrap().1,
        "tap-code-kernel-dev-1.0.10-windows-x64.zip"
    );
    let dir = tempfile::tempdir()?;
    app.updates.remember_install(dir.path())?;
    let path = dir.path().join(CHANNEL);
    assert_eq!(std::fs::read_to_string(&path)?, FORK);
    std::fs::write(&path, OFFICIAL)?;
    app.updates.remember_install(dir.path())?;
    assert_eq!(std::fs::read_to_string(path)?, OFFICIAL);
    for result in [Err(anyhow::anyhow!("offline")), Ok(vec![])] {
        app.updates.finish_check(result);
        let retry = card(&mut app);
        assert!(
            retry
                .0
                .actions
                .iter()
                .any(|a| a.label == "重试" && a.confirm)
        );
        assert!(!has(&retry, "component.install") && app.updates.target.is_none());
        app.updates.finish_check(Ok(offers.clone()));
        assert!(has(&card(&mut app), "component.install"));
    }
    app.updates.clear();
    assert!(!has(&card(&mut app), "component.install"));
    app.updates.repo = "demo/core".into();
    app.updates
        .finish_check(catalog::parse(&rows, "demo/core", true));
    let custom = card(&mut app);
    assert!(has(&custom, "feed.select") && !has(&custom, "component.install"));
    Ok(())
}

#[test]
fn single_upgrade_is_bound_to_the_release_and_requires_an_idle_local_service() {
    let mut app = App {
        combined: true,
        rows: true,
        ..Default::default()
    };
    let u = &mut app.updates;
    u.repo = FORK.into();
    u.stage = true;
    u.idle = true;
    let source = Source {
        repository: FORK.into(),
        version: "dev-0.0.7".into(),
        digest: "a".repeat(64),
        url: String::new(),
    };
    u.finish_check(Ok(vec![Offer {
        version: source.version.clone(),
        source: Some(source),
        notes: "changes".into(),
        size: None,
    }]));
    let old = Some("dev-0.0.6");
    let has = |v: &View, id: &str| v.0.actions.iter().any(|a| a.id == id && a.confirm);
    let v = app.update_card(old, true, true);
    assert!(has(&v, "component.upgrade") && !has(&v, "feed.select"));
    assert!(!v.0.body.contains("SHA-256"));
    assert!(app.updates.upgrade_plan("dev-0.0.5").is_err());
    assert!(app.updates.upgrade_plan("dev-0.0.6").is_ok());
    for (combined, connected, idle) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        app.combined = combined;
        app.updates.idle = idle;
        let card = app.update_card(old, true, connected);
        assert!(has(&card, "component.install") && !has(&card, "component.upgrade"));
        assert!(app.updates.upgrade_plan("dev-0.0.6").is_err());
    }
    assert!(has(&app.update_card(old, false, false), "component.update"));
    app.updates.idle = true;
    assert!(
        app.update_card(Some("dev-0.0.7"), true, true)
            .0
            .body
            .contains("已是最新")
    );
    for current in ["dev-0.0.8", "pre-0.0.4", "v1.0.0"] {
        let card = app.update_card(Some(current), true, true);
        assert!(!has(&card, "component.upgrade"));
        assert!(has(&card, "feed.select"));
    }
}

#[test]
fn update_source_is_compact_but_the_picker_and_results_identify_the_repository() {
    let mut app = App {
        rows: true,
        ..App::default()
    };
    app.updates.repo = FORK.into();
    let compact = app.update_card(None, false, false);
    assert!(compact.1.controls.is_empty());
    assert_eq!(compact.2.rows[0].value, format!("自维护版 · {FORK}"));
    let installed = app.update_card(Some("dev-0.0.5"), false, false);
    assert_eq!(installed.2.rows[0].value, "自维护版");
    app.updates.settings = true;
    let card = app.update_card(None, false, false);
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
    app.updates.settings = false;
    app.updates.error = Some("offline".into());
    let failed = app.update_card(None, false, false);
    assert!(failed.0.body.contains(FORK));
    assert!(failed.0.actions.iter().any(|a| a.id == "feed.close"));
    app.updates.clear();
    app.rows = false;
    app.updates.settings = true;
    let legacy = app.update_card(None, false, false);
    assert!(legacy.0.body.contains(FORK));
    let crate::sdk::Control::Choice { options, .. } = &legacy.1.controls[0] else {
        panic!()
    };
    assert!(options.iter().all(|o| o.detail.is_none()));
}
