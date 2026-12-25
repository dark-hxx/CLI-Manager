//! 只调用 CLI 的原生续聊入口。文件名、历史正文和项目的任意启动参数均不参与拼接。
use super::{
    Workspace,
    reader::{Entry, same_directory},
};
use crate::{
    model::{Language, Project, Settings, Tool},
    style::*,
};
use gpui::{Context, Div, FontWeight, prelude::*, px};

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

impl Entry {
    pub(super) fn can_resume(&self) -> bool {
        if self.adapter.is_some() {
            return false;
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
                .get(self.tool)
                .is_some_and(|root| self.belongs_to(root))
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
        lang: Language,
        provider: Option<&mut crate::provider::LaunchProvider>,
    ) -> anyhow::Result<String> {
        anyhow::ensure!(tool == self.tool && tool == self.entry.tool, "CLI mismatch");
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
            home,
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
        lang: Language,
        provider: Option<&mut crate::provider::LaunchProvider>,
    ) -> anyhow::Result<String> {
        use std::io::{Read, Seek};
        let mut file = crate::subagents::verified_parent(source)?;
        file.rewind()?;
        let mut head = Vec::new();
        file.take(256 * 1024).read_to_end(&mut head)?;
        let header = super::parse::parse(source.tool, &head, || true);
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
            home,
            lang,
            provider,
            header,
        )
    }
    fn verified_arguments(
        tool: Tool,
        root: &std::path::Path,
        project_env: &str,
        home: Option<&std::path::Path>,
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
            native_source(tool, root, home),
            lang.t(
                "请选择 CLI 原生历史目录",
                "Select the CLI's own history folder"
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

pub(super) struct Review {
    target: Option<u64>,
    selecting: bool,
}

impl Review {
    fn new(item: &Entry, prefs: &Settings, scope: Option<u64>) -> Self {
        let mut eligible = prefs
            .projects
            .iter()
            .filter(|p| item.matches_project(p, prefs));
        let first = eligible.next().map(|p| p.id);
        // 右击某项目时，即使同一路径只有另一个配置匹配，也不能替用户选中那个配置。
        let target = if let Some(id) = scope {
            prefs
                .project(id)
                .filter(|p| item.matches_project(p, prefs))
                .map(|p| p.id)
        } else if eligible.next().is_none() {
            first
        } else {
            None
        };
        Self {
            target,
            selecting: target.is_none() && first.is_some(),
        }
    }
}

impl Workspace {
    pub(super) fn review_resume(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.sessions.selected() else {
            return;
        };
        if !item.can_resume()
            || !self.sessions.transcript.ready()
            || self.sessions.request.is_some()
            || self.history_writing()
        {
            return;
        }
        self.sessions.review = Some(Review::new(
            item,
            &self.prefs,
            self.sessions.project.filter(|_| self.sessions.scoped),
        ));
        cx.notify();
    }

    fn confirm_resume(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self
            .sessions
            .review
            .as_ref()
            .and_then(|review| review.target)
        else {
            return;
        };
        let Some(entry) = self.sessions.selected() else {
            return;
        };
        if !self
            .prefs
            .project(id)
            .is_some_and(|p| entry.matches_project(p, &self.prefs))
        {
            return;
        }
        let mut entry = entry.clone();
        entry.title = String::new();
        entry.when = String::new();
        self.launch_resume(
            id,
            Resume {
                tool: entry.tool,
                entry,
            },
            cx,
        );
    }

    pub(super) fn resume_review(
        &self,
        entry: &Entry,
        review: &Review,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let choices: Vec<_> = self
            .prefs
            .projects
            .iter()
            .filter(|p| entry.matches_project(p, &self.prefs))
            .collect();
        let selected = choices
            .iter()
            .copied()
            .find(|p| Some(p.id) == review.target);
        let content=col().flex_1().min_h_0().gap(px(10.)).p(px(14.))
            .child(text(self.t("确认续聊项目","Resume in project"),15.,p.text).font_weight(FontWeight::SEMIBOLD))
            .child(text(&entry.title,13.,p.sub).truncate())
            .child(text(self.t("仅匹配同一目录和工具的本地项目。将使用所选项目当前的供应商与环境，不沿用自定义启动参数。历史内容可能发送给该供应商。","Same folder and CLI only. Uses the selected provider and environment without custom arguments. This may send conversation data to that provider."),12.,p.sub).line_height(px(18.)));
        let content = if choices.is_empty() {
            content.child(text(
                self.t(
                    "没有匹配项目。请先创建同路径、同 CLI 的本地终端。",
                    "Create a matching local project with this folder and CLI first.",
                ),
                13.,
                p.accent,
            ))
        } else {
            let label = selected
                .map(|p| format!("{}  #{}", p.name, p.id))
                .unwrap_or_else(|| self.t("选择项目", "Choose a project").to_owned());
            content.child(
                p.button("resume-target", "")
                    .justify_between()
                    .child(text(label, 13., p.text).min_w_0().truncate())
                    .child(icon(DOWN, 14., p.sub))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if let Some(r) = &mut ui.sessions.review {
                            r.selecting = !r.selecting;
                            cx.notify();
                        }
                    })),
            )
        };
        let description = |project: &Project| {
            let name = self.prefs.provider(project, entry.tool).map_or_else(
                || self.t("跟随 CLI 默认配置", "CLI default"),
                |p| p.name.as_str(),
            );
            format!("{} · {name}", entry.tool.label())
        };
        let content = if review.selecting {
            content.children(choices.iter().map(|project| {
                let id = project.id;
                p.button(("resume-project", id), "")
                    .justify_start()
                    .child(
                        text(
                            format!("{} #{id} · {}", project.name, description(project)),
                            13.,
                            p.sub,
                        )
                        .truncate(),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(r) = &mut ui.sessions.review {
                            r.target = Some(id);
                            r.selecting = false;
                            cx.notify();
                        }
                    }))
            }))
        } else if let Some(project) = selected {
            content.child(text(description(project), 13., p.accent))
        } else {
            content
        };
        col()
            .flex_1()
            .min_h_0()
            .child(
                col()
                    .id("resume-review")
                    .overflow_y_scroll()
                    .flex_1()
                    .min_h_0()
                    .child(content.flex_none()),
            )
            .child(
                row()
                    .p(px(10.))
                    .flex_none()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        p.button("resume-cancel", self.t("取消", "Cancel"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.sessions.review = None;
                                cx.notify();
                            })),
                    )
                    .when(selected.is_some() && !review.selecting, |el| {
                        el.child(
                            p.primary("resume-start")
                                .h(px(32.))
                                .text_size(px(13.))
                                .child(self.t("在新标签续聊", "Resume in new tab"))
                                .on_click(cx.listener(|ui, _, _, cx| ui.confirm_resume(cx))),
                        )
                    }),
            )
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
        (Some("fardock"), "fardock"),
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
            request.arguments(tool, "", Some(home), Language::English, plan)
        };
        assert_eq!(build(None)?, format!("resume {sid}"));
        let source = request.agent_source().unwrap();
        let restart = |s| Resume::restart(s, "", Some(home), Language::English, None);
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
        let build = |env, home| request.arguments(tool, env, Some(home), Language::English, None);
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
    let sid = std::env::var("FARDOCK_HANDOFF_FIXTURE")?;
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
        resume.arguments(tool, "", Some(&home), Language::English, None)?,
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
            resume.arguments(tool, "", Some(&home), Language::English, None)?,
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
    let restart = |path| Resume::restart(&source, "", Some(path), Language::English, None);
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
            .arguments(Tool::Claude, "", None, Language::English, None)
            .is_err()
    );
    assert!(
        resume
            .arguments(Tool::Codex, "", None, Language::English, None)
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
    let review = Review::new(&entry, &prefs, Some(id));
    assert!(review.selecting && review.target.is_none());
    assert_eq!(Review::new(&entry, &prefs, None).target, Some(other));
    prefs.project_mut(id).unwrap().tool = Some(Tool::Claude);
    assert_eq!(Review::new(&entry, &prefs, Some(id)).target, Some(id));
    assert!(Review::new(&entry, &prefs, None).selecting);
    prefs.project_mut(id).unwrap().ssh = Some("remote".into());
    assert!(!entry.matches_project(prefs.project(id).unwrap(), &prefs));
    prefs.project_mut(other).unwrap().path = tmp.path().join("other");
    assert!(!entry.matches_project(prefs.project(other).unwrap(), &prefs));
    std::fs::write(&file, b"changed")?;
    assert!(entry.verified_header(sid).is_none());
    Ok(())
}
