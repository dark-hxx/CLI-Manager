//! 只调用 CLI 的原生续聊入口。文件名、历史正文和项目的任意启动参数均不参与拼接。
use super::{
    Field, Sessions, Workspace,
    reader::{Entry, same_directory},
};
use crate::{
    editor::sized_tool_icon,
    model::{Language, Project, Settings, Tool},
    style::*,
};
use gpui::{Context, Div, FontWeight, MouseButton, Stateful, prelude::*, px, rgb};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Identity {
    id: Option<String>,
    ambiguous: bool,
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        && id.bytes().any(|c| c != b'-' && c != b'0')
}

impl Identity {
    pub(super) fn reject(&mut self) {
        self.ambiguous = true;
    }

    pub(super) fn observe(&mut self, id: Option<&str>) {
        let Some(id) = id else { return };
        if !valid_id(id) || self.id.as_ref().is_some_and(|v| v != id) {
            self.ambiguous = true;
        } else if self.id.is_none() {
            self.id = Some(id.to_owned());
        }
    }
    pub(super) fn value(&self) -> Option<&str> {
        if self.ambiguous {
            None
        } else {
            self.id.as_deref()
        }
    }
}

pub(crate) fn native_source(
    tool: Tool,
    root: &std::path::Path,
    home: Option<&std::path::Path>,
) -> bool {
    crate::model::cli_home::history_dir(tool, home).is_some_and(|p| same_directory(&p, root))
}

/// `place` 是 CLI 将要运行的发行版。记录与 CLI 不在同一环境时，同一 ID 找不到会话，直接拒绝。
pub(crate) fn resumes_in(
    tool: Tool,
    root: &std::path::Path,
    home: Option<&std::path::Path>,
    place: Option<&crate::wsl::Place>,
) -> bool {
    match (place, crate::wsl::unc(root)) {
        (None, None) => native_source(tool, root, home),
        (Some(place), Some((distro, _))) => {
            let suffix = match tool {
                Tool::Codex => ".codex/sessions",
                Tool::Claude => ".claude/projects",
                _ => return false,
            };
            place
                .distro
                .as_deref()
                .is_some_and(|own| own.eq_ignore_ascii_case(&distro))
                && root.ends_with(suffix)
                && home.is_none_or(|home| native_source(tool, root, Some(home)))
        }
        _ => false,
    }
}

fn valid_extra_resume_id(tool: Tool, id: &str) -> bool {
    match tool {
        Tool::Agy => valid_id(id),
        Tool::OpenCode => id.strip_prefix("ses_").is_some_and(|s| {
            !s.is_empty() && s.len() <= 124 && s.bytes().all(|b| b.is_ascii_alphanumeric())
        }),
        Tool::Pi | Tool::Omp | Tool::Kimi | Tool::Grok => {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        }
        _ => false,
    }
}

fn extra_resume_flag(tool: Tool) -> Option<&'static str> {
    Some(match tool {
        Tool::Agy => "--conversation",
        Tool::OpenCode | Tool::Pi | Tool::Kimi => "--session",
        Tool::Grok | Tool::Omp => "--resume",
        _ => return None,
    })
}

impl Entry {
    /// 来源对应的 CLI 是否有原生续聊入口；单条记录能否续聊仍由 `can_resume` 判断。
    pub(super) fn resume_supported(&self) -> bool {
        self.adapter.is_none_or(|kind| {
            matches!(
                kind,
                super::adapters::Kind::Antigravity
                    | super::adapters::Kind::Grok
                    | super::adapters::Kind::Kimi
                    | super::adapters::Kind::Pi
                    | super::adapters::Kind::Omp
                    | super::adapters::Kind::OpenCode
            )
        })
    }

    pub(super) fn can_resume(&self) -> bool {
        if self.adapter.is_some() {
            return self.resume_supported()
                && self.native_source
                && self
                    .native_id
                    .as_deref()
                    .is_some_and(|id| valid_extra_resume_id(self.tool, id))
                && self.cwd.is_some();
        }
        self.parent_id.is_none()
            && self.native_source
            && self.native_id.is_some()
            && self.cwd.is_some()
    }

    fn matches_project(&self, project: &Project, prefs: &Settings) -> bool {
        self.can_resume()
            && project.ssh.is_none()
            && project.tool == Some(self.tool)
            && self
                .cwd
                .as_ref()
                .is_some_and(|cwd| same_directory(cwd, &project.path))
            && prefs
                .session_sources
                .root_in(self.tool, crate::wsl::place(project, prefs.shell).as_ref())
                .is_some_and(|root| self.belongs_to(&root))
    }
}

pub(crate) struct Resume {
    pub(crate) tool: Tool,
    entry: Entry,
}

impl Resume {
    pub(crate) fn agent_source(&self) -> Option<crate::subagents::Source> {
        self.entry.agent_source()
    }

    pub(crate) fn matches(&self, project: &Project, prefs: &Settings) -> bool {
        self.entry.matches_project(project, prefs)
    }

    // 仅限配置和 CLI 原生目录一致；导入的副本可以预览，但不能冒充其他目录的会话。
    pub(crate) fn arguments(
        &self,
        tool: Tool,
        project_env: &str,
        home: Option<&std::path::Path>,
        place: Option<&crate::wsl::Place>,
        lang: Language,
        provider: Option<&mut crate::provider::LaunchProvider>,
    ) -> anyhow::Result<String> {
        anyhow::ensure!(tool == self.tool && tool == self.entry.tool, "CLI mismatch");
        if let Some(kind) = self.entry.adapter {
            let flag = extra_resume_flag(tool).ok_or_else(|| anyhow::anyhow!("Unsupported CLI"))?;
            anyhow::ensure!(
                place.is_none(),
                lang.t(
                    "记录不在此项目 CLI 使用的历史目录中",
                    "This record is outside the history folder used by the project's CLI"
                )
            );
            let id = self
                .entry
                .native_id
                .as_deref()
                .filter(|s| valid_extra_resume_id(tool, s))
                .ok_or_else(|| anyhow::anyhow!("Invalid local conversation ID"))?;
            anyhow::ensure!(
                kind.detect()
                    .is_some_and(|default| same_directory(&default, &self.entry.root)),
                lang.t(
                    "记录不在此项目 CLI 使用的历史目录中",
                    "This record is outside the history folder used by the project's CLI"
                )
            );
            self.entry.file.open().map_err(|_| {
                anyhow::anyhow!(lang.t(
                    "记录已变化，请重选会话",
                    "Record changed. Select the session again."
                ))
            })?;
            return Ok(format!("{flag} {id}"));
        }
        let id = self
            .entry
            .native_id
            .as_deref()
            .filter(|s| valid_id(s))
            .ok_or_else(|| anyhow::anyhow!("Invalid local conversation ID"))?;
        let header = self.entry.verified_header(id).ok_or_else(|| {
            anyhow::anyhow!(lang.t(
                "记录已变化，请重选会话",
                "Record changed. Select the session again."
            ))
        })?;
        Self::verified_arguments(
            tool,
            &self.entry.root,
            project_env,
            (home, place),
            lang,
            provider,
            header,
        )
    }

    // 闭窗后原生记录可能仍会追加；重新打开并校验主会话，不用旧索引长度或最近一条历史猜测。
    pub(crate) fn restart(
        source: &crate::subagents::Source,
        project_env: &str,
        home: Option<&std::path::Path>,
        place: Option<&crate::wsl::Place>,
        lang: Language,
        provider: Option<&mut crate::provider::LaunchProvider>,
    ) -> anyhow::Result<String> {
        if let Some(flag) = extra_resume_flag(source.tool) {
            anyhow::ensure!(
                place.is_none()
                    && valid_extra_resume_id(source.tool, &source.parent)
                    && super::adapters::Kind::from_tool(source.tool)
                        .and_then(|k| k.detect())
                        .is_some_and(|default| same_directory(&default, &source.root)),
                lang.t(
                    "记录不在此项目 CLI 使用的历史目录中",
                    "This record is outside the history folder used by the project's CLI"
                )
            );
            anyhow::ensure!(
                crate::local_fs::local_drive_metadata(&source.file).is_some_and(|m| m.is_file()),
                "Conversation changed"
            );
            return Ok(format!("{flag} {}", source.parent));
        }
        use std::io::{Read, Seek};
        let mut file = crate::subagents::verified_parent(source)?;
        file.rewind()?;
        let mut head = Vec::new();
        file.take(256 * 1024).read_to_end(&mut head)?;
        let mut header = super::parse::parse(source.tool, &head, || true);
        header.cwd = header
            .cwd
            .map(|dir| crate::wsl::record_dir(&source.file, dir));
        anyhow::ensure!(
            header.identity.value() == Some(source.parent.as_str())
                && header.parent_id.is_none()
                && header
                    .cwd
                    .as_deref()
                    .is_some_and(|cwd| same_directory(cwd, &source.cwd)),
            "Conversation changed"
        );
        Self::verified_arguments(
            source.tool,
            &source.root,
            project_env,
            (home, place),
            lang,
            provider,
            header,
        )
    }
    fn verified_arguments(
        tool: Tool,
        root: &std::path::Path,
        project_env: &str,
        (home, place): (Option<&std::path::Path>, Option<&crate::wsl::Place>),
        lang: Language,
        provider: Option<&mut crate::provider::LaunchProvider>,
        header: super::parse::Conversation,
    ) -> anyhow::Result<String> {
        use anyhow::ensure;
        let (variable, flag) = match tool {
            Tool::Codex => ("CODEX_HOME", "resume"),
            Tool::Claude => ("CLAUDE_CONFIG_DIR", "--resume"),
            _ => anyhow::bail!("Unsupported CLI"),
        };
        let overrides =
            crate::terminal::parse_env(project_env, lang).map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            !overrides.keys().any(|name| [
                variable,
                "HOME",
                "USERPROFILE",
                "HOMEDRIVE",
                "HOMEPATH"
            ]
            .iter()
            .any(|key| name.eq_ignore_ascii_case(key))),
            lang.t(
                "项目覆盖了 CLI 配置目录",
                "Custom CLI home in project environment"
            )
        );
        ensure!(
            resumes_in(tool, root, home, place),
            lang.t(
                "记录不在此项目 CLI 使用的历史目录中",
                "This record is outside the history folder used by the project's CLI"
            )
        );
        let id = header
            .identity
            .value()
            .filter(|s| valid_id(s))
            .ok_or_else(|| anyhow::anyhow!("Invalid local conversation ID"))?;
        if let (Tool::Codex, Some(plan), Some(id)) = (tool, provider, header.model_provider) {
            plan.resume_codex(id)?;
        }
        Ok(format!("{flag} {id}"))
    }
}

/// 多个项目配置匹配同一会话时的选择弹窗，`None` 分组收纳未归入分组的项目。
pub(super) struct Choice {
    session: u64,
    collapsed: HashSet<Option<u64>>,
}

impl Sessions {
    pub(super) fn close_resume_choice(&mut self) {
        if self.resume_choice.take().is_some() {
            self.field = None;
        }
    }

    /// 搜索时展开全部分组，避免匹配项藏在折叠的分组里。
    pub(super) fn expand_resume_groups(&mut self) {
        if !self.resume_query.query.trim().is_empty()
            && let Some(choice) = &mut self.resume_choice
        {
            choice.collapsed.clear();
        }
    }
}

type Group<'a> = (Option<u64>, &'a str, Vec<&'a Project>);

fn resume_groups<'a>(
    item: &Entry,
    prefs: &'a Settings,
    query: &str,
    other: &'a str,
) -> Vec<Group<'a>> {
    let query = query.trim().to_lowercase();
    let mut groups: Vec<Group> = Vec::new();
    for project in prefs
        .projects
        .iter()
        .filter(|p| item.matches_project(p, prefs))
        .filter(|p| {
            query.is_empty()
                || format!("{}\n{}\n{}", p.name, p.path.display(), item.tool.label())
                    .to_lowercase()
                    .contains(&query)
        })
    {
        let folder = project.parent.and_then(|id| prefs.folder(id));
        let id = folder.map(|f| f.id);
        if let Some(group) = groups.iter_mut().find(|g| g.0 == id) {
            group.2.push(project);
        } else {
            let name = folder.map_or(other, |f| f.name.as_str());
            groups.push((id, name, vec![project]));
        }
    }
    groups.sort_by(|a, b| a.1.cmp(b.1));
    groups
}

/// 可直接续聊的项目。返回 None 表示没有匹配项目，或需要用户选择。
fn resume_target(item: &Entry, prefs: &Settings, scope: Option<u64>) -> Option<u64> {
    let mut eligible = prefs
        .projects
        .iter()
        .filter(|p| item.matches_project(p, prefs))
        .map(|p| p.id);
    // 从某项目进入时，即使同一路径只有另一个配置匹配，也不能替用户选中那个配置。
    if scope.is_some() {
        return eligible.find(|id| Some(*id) == scope);
    }
    let first = eligible.next();
    first.filter(|_| eligible.next().is_none())
}

impl Workspace {
    pub(super) fn resume_selected(&mut self, cx: &mut Context<Self>) {
        if self.sessions.transcript.ready()
            && let Some(id) = self.sessions.selected
        {
            self.resume_history(id, cx);
        }
    }

    pub(super) fn resume_history(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(item) = self.sessions.entry(id).filter(|e| e.can_resume()) else {
            return;
        };
        if self.sessions.request.is_some() || self.history_writing() {
            self.show(
                self.t(
                    "请等历史会话处理完成后再继续",
                    "Wait for session history to finish updating",
                ),
                cx,
            );
            return;
        }
        let scope = self.sessions.project.filter(|_| self.sessions.scoped);
        if let Some(project) = resume_target(item, &self.prefs, scope) {
            self.start_resume(id, project, cx);
            return;
        }
        self.preedit.clear();
        self.sessions.blur_controls();
        self.sessions.resume_query = Default::default();
        self.sessions.resume_choice = Some(Choice {
            session: id,
            collapsed: HashSet::new(),
        });
        self.sessions.field = Some(Field::Resume);
        cx.notify();
    }

    fn start_resume(&mut self, id: u64, project: u64, cx: &mut Context<Self>) {
        let Some(entry) = self.sessions.entry(id) else {
            return;
        };
        if !self
            .prefs
            .project(project)
            .is_some_and(|p| entry.matches_project(p, &self.prefs))
        {
            return;
        }
        let mut entry = entry.clone();
        entry.title = String::new();
        entry.when = String::new();
        self.sessions.close_resume_choice();
        self.launch_resume(
            project,
            Resume {
                tool: entry.tool,
                entry,
            },
            cx,
        );
    }

    pub(super) fn close_resume_choice(&mut self, cx: &mut Context<Self>) {
        self.preedit.clear();
        self.sessions.close_resume_choice();
        cx.notify();
    }

    pub(crate) fn resume_dialog(&self, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let choice = self.sessions.resume_choice.as_ref()?;
        let session = choice.session;
        let entry = self.sessions.entry(session)?;
        let available = self
            .prefs
            .projects
            .iter()
            .any(|p| entry.matches_project(p, &self.prefs));
        let close = self.t("关闭", "Close");
        let header = col()
            .flex_none()
            .px(px(8.))
            .pt(px(4.))
            .pb(px(8.))
            .gap(px(6.))
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(FOLDER, 15., p.muted))
                    .child(
                        text(
                            self.t("选择项目配置", "Select Project Configuration"),
                            14.,
                            p.text,
                        )
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .child(
                        p.icon_button("resume-close", CROSS)
                            .rounded_full()
                            .tooltip(p.tip(close))
                            .on_click(cx.listener(|ui, _, _, cx| ui.close_resume_choice(cx))),
                    ),
            )
            .child(
                text(
                    if available {
                        self.t(
                            "请选择用于恢复会话的项目，将使用该项目当前的供应商与环境。",
                            "Select the project used to resume this session. Its current provider and environment will be used.",
                        )
                    } else {
                        self.t(
                            "未找到匹配项目。请先创建同路径、同 CLI 的本地项目。",
                            "No matching project. Create a local project with this folder and CLI first.",
                        )
                    },
                    12.,
                    p.sub,
                )
                .line_height(px(18.)),
            );
        let card = col()
            .id("resume-dialog")
            .occlude()
            .w(px(360.))
            .max_w_full()
            .max_h_full()
            .p(px(8.))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .shadow_lg()
            .child(header)
            .when(available, |card| {
                card.child(
                    self.history_field(
                        Field::Resume,
                        self.t("输入项目名、路径或 CLI", "Enter project name, path, or CLI"),
                        p,
                        cx,
                    )
                    .flex_none()
                    .mb(px(4.)),
                )
                .child(self.resume_project_list(entry, choice, p, cx))
            });
        Some(
            col()
                .absolute()
                .inset_0()
                .occlude()
                .items_center()
                .justify_center()
                .p(px(16.))
                .bg(gpui::rgba(0x00000080))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.close_resume_choice(cx);
                    }),
                )
                .child(card),
        )
    }

    fn resume_project_list(
        &self,
        entry: &Entry,
        choice: &Choice,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let session = entry.id;
        let badge = crate::settings::mix(p.panel, p.text, 10);
        let groups = resume_groups(
            entry,
            &self.prefs,
            &self.sessions.resume_query.query,
            self.t("其他", "Other"),
        );
        let list = col()
            .id("resume-projects")
            .min_h_0()
            .max_h(px(288.))
            .overflow_y_scroll()
            .gap(px(4.))
            .pr(px(4.));
        if groups.is_empty() {
            return list.child(row().justify_center().px(px(8.)).py(px(20.)).child(text(
                self.t("未找到匹配项目", "No matching projects"),
                12.,
                p.muted,
            )));
        }
        list.children(groups.into_iter().map(|(group, name, projects)| {
            let collapsed = choice.collapsed.contains(&group);
            let count = projects.len();
            let heading = row()
                .id(("resume-group", group.unwrap_or(u64::MAX)))
                .h(px(28.))
                .flex_none()
                .gap(px(6.))
                .px(px(8.))
                .rounded_lg()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(icon(if collapsed { CHEVRON } else { DOWN }, 12., p.sub))
                .child(icon(FOLDER, 13., p.sub))
                .child(
                    text(name, 12., p.sub)
                        .font_weight(FontWeight::MEDIUM)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(
                    text(count.to_string(), 10., p.sub)
                        .px(px(6.))
                        .rounded_full()
                        .bg(rgb(badge)),
                )
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if let Some(choice) = &mut ui.sessions.resume_choice
                        && !choice.collapsed.remove(&group)
                    {
                        choice.collapsed.insert(group);
                    }
                    cx.notify();
                }));
            col()
                .flex_none()
                .gap(px(2.))
                .child(heading)
                .when(!collapsed, |el| {
                    el.children(projects.into_iter().map(|project| {
                        let id = project.id;
                        let provider = self.prefs.provider(project, entry.tool).map_or_else(
                            || self.t("跟随 CLI 默认配置", "CLI default"),
                            |p| p.name.as_str(),
                        );
                        let detail = format!("{} · {provider}", entry.tool.label());
                        row()
                            .id(("resume-project", id))
                            .min_h(px(36.))
                            .flex_none()
                            .gap(px(8.))
                            .py(px(6.))
                            .pl(px(28.))
                            .pr(px(8.))
                            .rounded_lg()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .tooltip(p.tip(format!(
                                "{}\n{}\n{detail}",
                                project.name,
                                project.path.display()
                            )))
                            .child(
                                row()
                                    .size(px(22.))
                                    .flex_none()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(rgb(badge))
                                    .child(sized_tool_icon(entry.tool, 15., p)),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        text(&project.name, 12., p.text)
                                            .font_weight(FontWeight::MEDIUM)
                                            .truncate(),
                                    )
                                    .child(text(detail, 10., p.muted).truncate()),
                            )
                            .on_click(
                                cx.listener(move |ui, _, _, cx| ui.start_resume(session, id, cx)),
                            )
                    }))
                })
        }))
    }
}

#[test]
fn ambiguous_or_unsafe_ids_are_never_launch_arguments() {
    let mut identity = Identity::default();
    let id = "12345678-1234-1234-1234-1234567890ab";
    for invalid in [
        "--last",
        "work & cmd",
        "../session",
        "00000000-0000-0000-0000-000000000000",
        "12345678-1234-1234-1234-1234567890a ",
    ] {
        assert!(!valid_id(invalid));
    }
    identity.observe(Some(id));
    identity.observe(Some(id));
    assert_eq!(identity.value(), Some(id));
    identity.observe(Some("12345678-1234-1234-1234-1234567890ac"));
    assert!(identity.value().is_none());
}

#[cfg(all(test, any(windows, target_os = "macos")))]
fn codex_fixture(home: &std::path::Path, endpoint: &str, document: &str) -> Settings {
    use crate::{
        model::Provider,
        provider::{KeyAction, Managed},
    };
    let tool = Tool::Codex;
    let mut prefs = Settings::default();
    prefs.session_sources.set_home(tool, Some(home.to_owned()));
    prefs
        .session_sources
        .set(tool, Some(home.join(".codex/sessions")));
    prefs.providers.push(Provider {
        id: 1,
        name: "Example".into(),
        target: String::new(),
        tool,
        managed: Some(Managed {
            model: "gpt-5".into(),
            base_url: endpoint.into(),
            headers: r#"{"X-Client":"desktop"}"#.into(),
            document: document.into(),
            ..Managed::new(tool)
        }),
    });
    prefs
        .change_key(
            1,
            KeyAction::Save {
                id: None,
                label: "QA",
                secret: "qa-only",
            },
        )
        .unwrap();
    prefs
}

#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
#[test]
fn verified_codex_resume_reuses_only_the_thread_id_and_provider_table_key() -> anyhow::Result<()> {
    use crate::provider::LaunchProvider;
    use serde_json::json;
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let cwd = home.join("sample");
    let tool = Tool::Codex;
    let sid = "12345678-9abc-1234-8abc-112233445566";
    let endpoint = "http://127.0.0.1:40001/v1";
    let prefs = codex_fixture(
        home,
        endpoint,
        "[model_providers.team-1]\nenv_key='TEAM_API_KEY'",
    );
    let root = prefs.session_sources.get(tool).unwrap();
    std::fs::create_dir_all(root)?;
    let file = root.join(format!("rollout-2026-12-14T10-54-10-{sid}.jsonl"));
    let item = &prefs.providers[0];
    for (id, expected) in [
        (Some("custom"), "custom"),
        (Some("cli_manager"), "cli_manager"),
        (Some("team_2"), "team_2"),
        (None, "team-1"),
        (Some("bad.key"), ""),
        (Some("openai"), ""),
        (Some("x' -c injected"), ""),
    ] {
        let meta = json!({"type":"session_meta","payload":{"id":sid,"cwd":cwd,
            "model_provider":id,"base_url":"https://untrusted.invalid","model":"untrusted"}});
        let turn = json!({"type":"turn_context","payload":{"model_provider":"untrusted"}});
        let msg = json!({"type":"response_item","payload":{"type":"message","role":"user",
            "content":"model_provider='untrusted'","model_provider":"untrusted"}});
        let data = format!("{meta}\n{turn}\n{msg}\n");
        std::fs::write(&file, &data)?;
        let entry = super::reader::scan(&prefs.session_sources, None, || true)
            .entries
            .remove(0);
        assert!(entry.can_resume());
        let request = Resume { tool, entry };
        let build = |plan: Option<&mut LaunchProvider>| {
            request.arguments(tool, "", Some(home), None, Language::English, plan)
        };
        assert_eq!(build(None)?, format!("resume {sid}"));
        let source = request.agent_source().unwrap();
        let restart = |s| Resume::restart(s, "", Some(home), None, Language::English, None);
        assert_eq!(restart(&source)?, format!("resume {sid}"));
        let mut different = source.clone();
        different.cwd = home.join("other");
        assert!(restart(&different).is_err());
        let mut profile = item.clone();
        profile.managed = None;
        profile.target = "work".into();
        let mut legacy = LaunchProvider::capture(&profile, &prefs);
        assert_eq!(build(Some(&mut legacy))?, format!("resume {sid}"));
        assert_eq!(
            legacy
                .prepare(tool, &[], &mut Default::default())?
                .target
                .as_deref(),
            Some("work")
        );

        let mut plan = LaunchProvider::capture(item, &prefs);
        let command = build(Some(&mut plan));
        if expected.is_empty() {
            assert!(command.is_err());
            continue;
        }
        let args: Vec<_> = command?.split_whitespace().map(str::to_string).collect();
        let mut env = std::collections::HashMap::new();
        let mut prepared = plan.prepare(tool, &args, &mut env)?;
        prepared.materialize(Some(home), &cwd, Language::English)?;
        assert_eq!(args, ["resume", sid]);
        let path = home
            .join(".codex")
            .join(format!("{}.config.toml", prepared.target.unwrap()));
        let raw = std::fs::read_to_string(path)?;
        assert!(!raw.contains("qa-only") && !raw.contains("untrusted"));
        let doc: toml::Table = toml::from_str(&raw)?;
        assert_eq!(doc["model_provider"].as_str(), Some(expected));
        let tables = doc["model_providers"].as_table().unwrap();
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[expected]["base_url"].as_str(), Some(endpoint));
        assert_eq!(
            tables[expected]["http_headers"]["X-Client"].as_str(),
            Some("desktop")
        );
        assert_eq!(tables[expected]["env_key"].as_str(), Some("TEAM_API_KEY"));
        assert_eq!(env["TEAM_API_KEY"], "qa-only");
        assert!(
            !args
                .iter()
                .any(|a| a.contains("untrusted") || a.contains("qa-only"))
        );
        assert_eq!(std::fs::read_to_string(&file)?, data);
        assert!(
            item.preview(&prefs)
                .unwrap()
                .contains("model_provider = \"team-1\"")
        );
        std::fs::write(&file, b"changed")?;
        assert!(build(None).is_err());
        assert!(restart(&source).is_err());
    }
    Ok(())
}

#[test]
fn history_native_preview_and_resume_verify_home_and_project() -> anyhow::Result<()> {
    use super::reader;
    use serde_json::json;
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("中文 Home");
    let cwd = home.join("工作 目录");
    std::fs::create_dir_all(&cwd)?;
    let sid = "12345678-9abc-1234-8abc-112233445566";
    for (tool, arg) in [(Tool::Claude, "--resume"), (Tool::Codex, "resume")] {
        let mut prefs = Settings::default();
        let id = prefs.select(cwd.clone());
        prefs.project_mut(id).unwrap().tool = Some(tool);
        let root = crate::model::cli_home::history_dir(tool, Some(&home)).unwrap();
        let dir = root.join("logs");
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(format!("{sid}.jsonl"));
        let text = if tool == Tool::Claude {
            json!({"type":"user","cwd":cwd,"sessionId":sid,"message":{"role":"user","content":"preview-only"}}).to_string()
        } else {
            let meta = json!({"type":"session_meta","payload":{"id":sid,"cwd":cwd}});
            let msg = json!({"type":"response_item","payload":{"type":"message","role":"user","content":"preview-only"}});
            format!("{meta}\n{msg}\n")
        };
        std::fs::write(&file, &text)?;
        prefs.session_sources.set_home(tool, Some(home.clone()));
        prefs.session_sources.set(tool, Some(root));
        let index = reader::scan(&prefs.session_sources, Some(&cwd), || true);
        let preview = reader::Index::preview(&index.entries, Some(tool), Some(&cwd)).unwrap();
        let entry = preview.entries[0].clone();
        assert_eq!(entry.title, "preview-only");
        assert!(entry.matches_project(prefs.project(id).unwrap(), &prefs));
        let request = Resume { tool, entry };
        let build =
            |env, home| request.arguments(tool, env, Some(home), None, Language::English, None);
        assert_eq!(build("", &home)?, format!("{arg} {sid}"));
        assert!(build("HOME=/different", &home).is_err());
        assert!(build("", &cwd).is_err());
        assert_eq!(std::fs::read_to_string(&file)?, text);
        std::fs::write(&file, b"changed")?;
        assert!(build("", &home).is_err());
    }
    Ok(())
}

#[test]
#[ignore = "Only run by the isolated Tap Code smoke test with a synthetic rollout"]
fn handoff_external_fixture() -> anyhow::Result<()> {
    use super::reader;
    let home = std::env::current_dir()?;
    let sid = std::env::var("CLI_MANAGER_HANDOFF_FIXTURE")?;
    let tool = Tool::Codex;
    let mut sources = reader::Sources::default();
    sources.set_home(tool, Some(home.clone()));
    sources.set(tool, Some(home.join(".codex/sessions")));
    let scan = reader::scan(&sources, Some(&home.join("sync-new")), || true);
    assert_eq!(scan.entries.len(), 1);
    let entry = scan.entries[0].clone();
    assert_eq!(entry.title, "Desktop fixture");
    assert_eq!(entry.message_count, 2);
    assert!(
        reader::search(&scan.entries, "Mobile fixture", || true)
            .hits
            .contains_key(&entry.id)
    );
    let resume = Resume { tool, entry };
    assert_eq!(
        resume.arguments(tool, "", Some(&home), None, Language::English, None)?,
        format!("resume {sid}")
    );
    Ok(())
}

#[test]
fn handoff_from_large_native_logs_refreshes_project_and_resumes_same_thread() -> anyhow::Result<()>
{
    use super::reader;
    use serde_json::json;
    use std::io::Write;
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("隔离 Home");
    let cwd = home.join("项目");
    std::fs::create_dir_all(&cwd)?;
    let sid = "12345678-9abc-1234-8abc-112233445566";
    for (tool, arg) in [(Tool::Claude, "--resume"), (Tool::Codex, "resume")] {
        let mut sources = reader::Sources::default();
        let root = crate::model::cli_home::history_dir(tool, Some(&home)).unwrap();
        let dir = root.join("logs");
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(format!("{sid}.jsonl"));
        let message = |role, text| match tool {
            Tool::Claude => {
                json!({"type":role,"sessionId":sid,"cwd":cwd,"message":{"role":role,"content":text}})
            }
            _ => {
                json!({"type":"response_item","payload":{"type":"message","role":role,"content":text}})
            }
        };
        let long = "x".repeat(300 * 1024);
        let header = if tool == Tool::Claude {
            json!({"type":"file-history-snapshot","snapshot":{"large":long}})
        } else {
            json!({"type":"session_meta","payload":{"id":sid,"cwd":cwd,"base_instructions":{"text":long}}})
        };
        let title = message("user", "桌面首问");
        std::fs::write(&file, format!("{header}\n{title}\n"))?;
        sources.set_home(tool, Some(home.clone()));
        sources.set(tool, Some(root));
        let initial = reader::scan(&sources, Some(&cwd), || true);
        assert_eq!(initial.entries.len(), 1, "{}", tool.command());
        let old = initial.entries[0].clone();
        assert!(old.can_resume());
        let reply = message("assistant", "手机端最后一条回复");
        writeln!(
            std::fs::OpenOptions::new().append(true).open(&file)?,
            "{reply}"
        )?;
        assert!(old.verified_header(sid).is_none());
        let refreshed = reader::catalog(&sources, Some(&cwd), initial, || true, |_, _, _| {});
        assert_eq!(refreshed.entries.len(), 1);
        let entry = refreshed.entries[0].clone();
        assert_eq!(entry.id, old.id);
        assert_eq!(entry.title, "桌面首问");
        assert_eq!(entry.message_count, 2);
        assert!(
            reader::search(&refreshed.entries, "手机端", || true)
                .hits
                .contains_key(&entry.id)
        );
        let resume = Resume { tool, entry };
        assert_eq!(
            resume.arguments(tool, "", Some(&home), None, Language::English, None)?,
            format!("{arg} {sid}")
        );
        assert!(
            reader::scan(&sources, Some(&home), || true)
                .entries
                .is_empty()
        );
    }
    Ok(())
}

#[test]
fn restart_claude_rechecks_native_root_and_rejects_sidechains() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let root = home.join(".claude/projects");
    let cwd = home.join("project");
    let sid = "12345678-9abc-1234-8abc-112233445566";
    std::fs::create_dir_all(&root)?;
    let file = root.join(format!("{sid}.jsonl"));
    let source = crate::subagents::Source {
        tool: Tool::Claude,
        root,
        cwd: cwd.clone(),
        parent: sid.to_string(),
        file: file.clone(),
    };
    let mut row = serde_json::json!({
        "type":"user", "sessionId":sid, "cwd":cwd,
        "message":{"role":"user","content":"never replay this"}
    });
    std::fs::write(&file, format!("{row}\n"))?;
    let restart = |path| Resume::restart(&source, "", Some(path), None, Language::English, None);
    assert_eq!(restart(home)?, format!("--resume {sid}"));
    assert!(restart(&cwd).is_err());
    row["isSidechain"] = true.into();
    std::fs::write(&file, format!("{row}\n"))?;
    assert!(restart(home).is_err());
    Ok(())
}

#[test]
fn scoped_resume_never_silently_switches_to_a_sibling_configuration() -> anyhow::Result<()> {
    use super::reader;
    use serde_json::json;
    let tmp = tempfile::tempdir()?;
    let mut prefs = Settings::default();
    let path = tmp.path().join("工作目录");
    let id = prefs.select(path.clone());
    let sid = "12345678-9abc-1234-8abc-112233445566";
    let file = tmp.path().join("a.jsonl");
    let line = json!({"type":"user","sessionId":sid,"cwd":path,"message":{"role":"user","content":"demo"}});
    std::fs::write(&file, line.to_string())?;
    prefs
        .session_sources
        .set(Tool::Claude, Some(tmp.path().to_owned()));
    let mut entry = reader::scan(&prefs.session_sources, None, || true)
        .entries
        .remove(0);
    assert!(!entry.can_resume());
    assert!(entry.verified_header(sid).is_some());
    let resume = Resume {
        tool: Tool::Claude,
        entry: entry.clone(),
    };
    assert!(
        resume
            .arguments(Tool::Claude, "", None, None, Language::English, None)
            .is_err()
    );
    assert!(
        resume
            .arguments(Tool::Codex, "", None, None, Language::English, None)
            .is_err()
    );
    // 模拟原生来源，不改变进程环境，也不访问真实 CLI 目录。
    entry.native_source = true;
    prefs.project_mut(id).unwrap().tool = Some(Tool::Codex);
    let mut second = prefs.project(id).unwrap().clone();
    second.id = prefs.allocate();
    let other = second.id;
    second.tool = Some(Tool::Claude);
    prefs.projects.push(second);
    assert!(resume_target(&entry, &prefs, Some(id)).is_none());
    assert_eq!(resume_target(&entry, &prefs, None), Some(other));
    prefs.project_mut(id).unwrap().tool = Some(Tool::Claude);
    assert_eq!(resume_target(&entry, &prefs, Some(id)), Some(id));
    assert!(resume_target(&entry, &prefs, None).is_none());
    let ids = |query: &str| -> Vec<Vec<u64>> {
        resume_groups(&entry, &prefs, query, "Other")
            .iter()
            .map(|g| g.2.iter().map(|p| p.id).collect())
            .collect()
    };
    assert_eq!(ids(""), [[id, other]]);
    assert_eq!(ids(" CLAUDE "), [[id, other]]);
    assert!(ids("no-such-project").is_empty());
    prefs.project_mut(id).unwrap().ssh = Some("remote".into());
    assert!(!entry.matches_project(prefs.project(id).unwrap(), &prefs));
    prefs.project_mut(other).unwrap().path = tmp.path().join("other");
    assert!(!entry.matches_project(prefs.project(other).unwrap(), &prefs));
    std::fs::write(&file, b"changed")?;
    assert!(entry.verified_header(sid).is_none());
    Ok(())
}

#[cfg(windows)]
#[test]
fn wsl_records_resume_only_in_their_own_distribution() {
    use crate::wsl::{Place, to_unc};
    let place = |name: &str| Place {
        distro: Some(name.into()),
        dir: "/home/test/app".into(),
    };
    let home = to_unc("Ubuntu", "/home/test").unwrap();
    let mut sources = super::Sources::default();
    assert!(sources.add_wsl(home.clone()));
    let (ubuntu, debian) = (place("ubuntu"), place("Debian"));
    let root = sources.root_in(Tool::Codex, Some(&ubuntu)).unwrap();
    assert_eq!(root, home.join(".codex").join("sessions"));
    // 未加入的发行版和本机都不能借用这份记录。
    assert!(
        sources
            .root_in(Tool::Codex, Some(&place("Debian")))
            .is_none()
    );
    assert!(sources.root_in(Tool::Codex, None).is_none());
    let resumes = |home, place| resumes_in(Tool::Codex, &root, home, place);
    assert!(resumes(None, Some(&ubuntu)));
    assert!(resumes(Some(home.as_path()), Some(&ubuntu)));
    assert!(!resumes(None, Some(&debian)));
    assert!(!resumes(None, None));
    let native = std::path::Path::new(r"C:\Users\test\.codex\sessions");
    assert!(!resumes_in(Tool::Codex, native, None, Some(&ubuntu)));

    // 指定了其他位置的 CLI Home 时，发行版的默认目录不再是该 CLI 使用的目录。
    let other = to_unc("Ubuntu", "/srv/cli").unwrap();
    sources.set_home(Tool::Codex, Some(other.clone()));
    assert_eq!(
        sources.root_in(Tool::Codex, Some(&ubuntu)),
        Some(other.join(".codex").join("sessions"))
    );
    assert!(!resumes(Some(other.as_path()), Some(&ubuntu)));
    sources.set_home(Tool::Codex, Some(r"D:\cli".into()));
    assert!(sources.root_in(Tool::Codex, Some(&ubuntu)).is_none());

    // 发行版内的路径区分大小写，发行版名称不区分。
    let path = |text: &str| std::path::PathBuf::from(text);
    assert!(same_directory(
        &path(r"\\wsl$\ubuntu\home\test\App"),
        &path(r"\\wsl.localhost\Ubuntu\home\test\App")
    ));
    assert!(!same_directory(
        &path(r"\\wsl$\Ubuntu\home\test\app"),
        &path(r"\\wsl.localhost\Ubuntu\home\test\App")
    ));
}

#[test]
fn antigravity_native_history_entry_is_resumable_only_when_verified() {
    use super::adapters::{Kind, scan};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let id = "018f0012-aaaa-4000-8181-0123456789ab";
    let file = format!("brain/{id}/.system_generated/logs/transcript.jsonl");
    let path = root.join(&file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        path,
        r#"{"type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>hello</USER_REQUEST>"}"#,
    )
    .unwrap();
    let (mut entries, _) = scan(Kind::Antigravity, root, vec![], &|| true);
    let entry = entries.pop().expect("Antigravity conversation indexed");
    assert!(entry.resume_supported());
    assert!(!entry.can_resume(), "an unverified source cannot resume");

    let mut entry = entry;
    entry.native_source = true;
    entry.cwd = Some(root.to_owned());
    assert!(entry.can_resume());

    entry.cwd = None;
    assert!(!entry.can_resume(), "a missing project path cannot resume");
}

#[test]
fn extra_cli_resume_ids_and_flags_match_native_contracts() {
    assert!(valid_extra_resume_id(
        Tool::Agy,
        "018f0012-aaaa-4000-8181-0123456789ab"
    ));
    assert!(!valid_extra_resume_id(Tool::Agy, "not-a-uuid"));
    assert!(valid_extra_resume_id(Tool::OpenCode, "ses_Abc123"));
    assert!(!valid_extra_resume_id(Tool::OpenCode, "bad_123"));
    assert!(valid_extra_resume_id(Tool::Pi, "session_01-a"));
    assert!(!valid_extra_resume_id(Tool::Pi, "../escape"));
    assert_eq!(extra_resume_flag(Tool::Agy), Some("--conversation"));
    assert_eq!(extra_resume_flag(Tool::OpenCode), Some("--session"));
    assert_eq!(extra_resume_flag(Tool::Pi), Some("--session"));
    assert_eq!(extra_resume_flag(Tool::Kimi), Some("--session"));
    assert_eq!(extra_resume_flag(Tool::Grok), Some("--resume"));
    assert_eq!(extra_resume_flag(Tool::Omp), Some("--resume"));
}
