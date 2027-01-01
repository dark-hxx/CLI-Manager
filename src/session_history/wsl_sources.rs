//! 发行版内的历史来源。只保存用户主目录位置，CLI 的标准目录由此推出；不写入发行版。
use super::Sources;
use crate::{
    model::Settings,
    style::{REFRESH, Theme, col, icon, row, text},
    workspace::{Page, Workspace},
};
use gpui::{Context, Div, FontWeight, prelude::*, px, rgb};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct State {
    listed: Option<Vec<String>>,
    // 本次运行已尝试过的发行版。失败后由用户在设置中重试，不反复启动它。
    attempted: Vec<String>,
    busy: bool,
    failed: Option<String>,
}

fn home(distro: &str) -> Option<PathBuf> {
    let place = crate::wsl::Place {
        distro: Some(distro.to_owned()),
        dir: "/".into(),
    };
    crate::wsl::to_unc(distro, &place.home().ok()?)
}

// 只包括实际在 WSL 中运行 CLI 的项目，不因为装有发行版就去启动它。
fn undecided(prefs: &Settings, attempted: &[String]) -> Vec<String> {
    let mut names = Vec::<String>::new();
    for project in &prefs.projects {
        let Some(name) = crate::wsl::place(project, prefs.shell).and_then(|p| p.distro) else {
            continue;
        };
        let known = |list: &[String]| list.iter().any(|old| old.eq_ignore_ascii_case(&name));
        if !prefs.session_sources.wsl_decided(&name) && !known(attempted) && !known(&names) {
            names.push(name);
        }
    }
    names
}

fn configured(sources: &Sources, distro: &str) -> bool {
    sources
        .wsl_homes()
        .iter()
        .filter_map(|home| crate::wsl::unc(home))
        .any(|(name, _)| name.eq_ignore_ascii_case(distro))
}

impl Workspace {
    /// 打开历史或启动 WSL 项目时，自动加入该项目所在发行版的默认历史目录。
    pub(crate) fn adopt_wsl_history(&mut self, cx: &mut Context<Self>) {
        if !cfg!(windows) || self.sessions.wsl.busy {
            return;
        }
        let names = undecided(&self.prefs, &self.sessions.wsl.attempted);
        if names.is_empty() {
            return;
        }
        self.sessions.wsl.attempted.extend(names.iter().cloned());
        self.add_wsl_sources(names, false, cx);
    }

    fn add_wsl_sources(&mut self, names: Vec<String>, chosen: bool, cx: &mut Context<Self>) {
        self.sessions.wsl.busy = true;
        self.sessions.wsl.failed = None;
        cx.notify();
        let task = cx.background_spawn(async move {
            names
                .into_iter()
                .map(|name| {
                    let home = home(&name);
                    (name, home)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |view, cx| {
            let found = task.await;
            let _ = view.update(cx, |ui, cx| {
                ui.sessions.wsl.busy = false;
                let mut changed = false;
                for (name, home) in found {
                    // 等待期间用户可能已移除该发行版，自动检测不能覆盖。
                    if !chosen && ui.prefs.session_sources.wsl_decided(&name) {
                        continue;
                    }
                    if home.is_some_and(|home| ui.prefs.session_sources.add_wsl(home)) {
                        changed = true;
                    } else if chosen {
                        ui.sessions.wsl.failed = Some(name);
                    }
                }
                if changed {
                    ui.wsl_sources_changed(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn wsl_sources_changed(&mut self, cx: &mut Context<Self>) {
        self.save();
        // 历史页正在显示的索引已不完整；其他页面在下次打开时重新扫描。
        if self.page == Page::Sessions && !self.history_writing() {
            self.scan_sessions(true, cx);
        } else {
            self.sessions.invalidate_index();
        }
    }

    fn list_wsl_sources(&mut self, cx: &mut Context<Self>) {
        if self.sessions.wsl.busy {
            return;
        }
        self.sessions.wsl.busy = true;
        self.sessions.wsl.failed = None;
        cx.notify();
        let task = cx.background_spawn(async { crate::settings::native::wsl::list() });
        cx.spawn(async move |view, cx| {
            let names = task.await;
            let _ = view.update(cx, |ui, cx| {
                ui.sessions.wsl.busy = false;
                ui.sessions.wsl.listed = Some(names);
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_wsl_source(&mut self, distro: String, cx: &mut Context<Self>) {
        if self.sessions.wsl.busy || self.history_writing() || !self.provider_writable(cx) {
            return;
        }
        if configured(&self.prefs.session_sources, &distro) {
            self.prefs.session_sources.remove_wsl(&distro);
            for tool in super::reader::TOOLS {
                self.agents.forget_wsl(tool, &distro);
            }
            self.wsl_sources_changed(cx);
            cx.notify();
        } else {
            self.add_wsl_sources(vec![distro], true, cx);
        }
    }

    pub(super) fn wsl_sources_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.sessions.wsl;
        let sources = &self.prefs.session_sources;
        let mut names: Vec<_> = sources
            .wsl_homes()
            .iter()
            .filter_map(|home| crate::wsl::unc(home))
            .map(|(name, home)| (name, Some(home)))
            .collect();
        for name in state.listed.iter().flatten() {
            if !configured(sources, name) {
                names.push((name.clone(), None));
            }
        }
        let status = if state.busy {
            Some((self.t("正在检查…", "Checking…").to_owned(), p.muted))
        } else if let Some(name) = &state.failed {
            let label = self.t(
                "无法读取发行版的用户主目录",
                "Cannot read the home folder of",
            );
            Some((format!("{label}: {name}"), p.red))
        } else if names.is_empty() && state.listed.is_some() {
            Some((
                self.t("未找到 WSL 发行版", "No WSL distributions found")
                    .to_owned(),
                p.muted,
            ))
        } else {
            None
        };
        let hint = self.t(
            "读取发行版内 Claude Code 和 Codex 的默认历史目录，用于历史、用量、续聊和子代理。在 WSL 中运行的项目会自动加入所在发行版；移除后不再自动加入。可在会话历史中删除记录，并从备份页恢复。",
            "Reads the default Claude Code and Codex history folders inside each distribution for history, usage, resume and subagents. Distributions used by WSL projects are added automatically; removed ones stay off. Records can be archived from Session History and restored from Backups.",
        );
        col()
            .gap(px(8.))
            .flex_none()
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        text(self.t("WSL 发行版", "WSL distributions"), 14., p.sub)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(gpui::div().flex_1())
                    .child(
                        p.button("wsl-history-list", "")
                            .h(px(27.))
                            .text_size(px(12.))
                            .child(icon(REFRESH, 13., p.sub))
                            .child(self.t("检测", "Detect"))
                            .when(state.busy, |button| button.opacity(0.6))
                            .on_click(cx.listener(|ui, _, _, cx| ui.list_wsl_sources(cx))),
                    ),
            )
            .child(text(hint, 12., p.sub).line_height(px(18.)))
            .children(names.into_iter().enumerate().map(|(i, (name, home))| {
                let active = home.is_some();
                let label = home.map_or_else(|| name.clone(), |home| format!("{name} · {home}"));
                let target = name;
                row()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.rail))
                    .child(text(label, 12.5, p.text).flex_1().min_w_0().truncate())
                    .child(self.switch_view(("wsl-history", i), active, p).on_click(
                        cx.listener(move |ui, _, _, cx| ui.toggle_wsl_source(target.clone(), cx)),
                    ))
            }))
            .children(status.map(|(label, tint)| text(label, 12., tint)))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::model::{Project, Tool};

    #[test]
    fn only_undecided_distributions_used_by_projects_are_probed() {
        let project = |id: u64, path: &str| -> Project {
            serde_json::from_value(serde_json::json!({
                "id": id, "name": "test", "path": path, "args": "", "group": "",
                "codex": null, "claude": null
            }))
            .unwrap()
        };
        let mut prefs = Settings::default();
        prefs.shell = Tool::PowerShell;
        prefs.projects = vec![
            project(1, r"\\wsl.localhost\Ubuntu\home\test\a"),
            project(2, r"\\wsl$\ubuntu\home\test\b"),
            project(3, r"\\wsl.localhost\Debian\srv\c"),
            project(4, r"D:\work"),
        ];
        assert_eq!(undecided(&prefs, &[]), ["Ubuntu", "Debian"]);
        assert_eq!(undecided(&prefs, &["debian".into()]), ["Ubuntu"]);
        let home = crate::wsl::to_unc("Ubuntu", "/home/test").unwrap();
        assert!(prefs.session_sources.add_wsl(home));
        prefs.session_sources.remove_wsl("Debian");
        assert!(undecided(&prefs, &[]).is_empty());
        assert!(configured(&prefs.session_sources, "ubuntu"));
        assert!(!configured(&prefs.session_sources, "Debian"));
        assert!(prefs.session_sources.valid() && !prefs.session_sources.empty());
    }
}
