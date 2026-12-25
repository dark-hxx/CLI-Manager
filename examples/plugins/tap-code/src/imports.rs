//! The provider secret never crosses plugin IPC. The host posts directly to
//! the verified service; bind only the returned ID for the original project.
use crate::{App, Client, View, core::key, local, sdk};
use anyhow::{Context, Result, ensure};

pub(crate) struct Pending {
    project: u64,
    tool: String,
    remote: String,
    backend: String,
}

impl App {
    pub(crate) fn begin_import(&mut self, tool: &str) -> Result<sdk::Reply> {
        ensure!(matches!(tool, "codex" | "claude"), "Unsupported tool");
        let c = Client::load()?.context("Connect to Core first")?;
        let project = self.project.context("Select a project")?;
        let binding = c
            .bindings
            .get(&project)
            .context("请先绑定项目 / Bind a project")?;
        let core = local::discover().context("本机内核不可用 / Local Core unavailable")?;
        ensure!(
            core.can_authorize() && core.base == c.base,
            "需已核验的本机内核 / Verified local Core required"
        );
        c.info()?;
        self.importing = Some(Pending {
            project,
            tool: tool.into(),
            remote: binding.project.clone(),
            backend: c.backend.clone(),
        });
        Ok(sdk::Reply::ImportProfile {
            base: c.base,
            backend_id: c.backend,
            token: c.token,
        })
    }

    pub(crate) fn finish_import(&mut self, result: sdk::ProfileResult) -> Result<View> {
        let p = self.importing.take().context("Stale operation")?;
        if let Some(error) = result.error {
            anyhow::bail!("{error}")
        }
        let profile = result.profile.context("No profile returned")?;
        let provider = result.provider.context("Missing provider")?;
        let mut c = Client::load()?.context("Connection changed")?;
        ensure!(
            Some(p.project) == self.project && p.backend == c.backend,
            "项目或内核已切换 / Context changed"
        );
        let info = c.info()?;
        ensure!(
            info["agents"]
                .as_array()
                .is_some_and(|agents| agents.iter().any(|a| a["id"] == p.tool
                    && a["profiles"]
                        .as_array()
                        .is_some_and(|list| list
                            .iter()
                            .any(|v| key(&v["id"]).ok() == Some(profile.as_str()))))),
            "已创建但尚未核实，请手动检查 Profile，勿重复导入 / Verify profile before retrying"
        );
        let b = c
            .bindings
            .get_mut(&p.project)
            .filter(|b| b.project == p.remote)
            .context("Binding changed")?;
        self.choices.mapping = None;
        b.sources.insert(p.tool.clone(), provider);
        b.profiles.insert(p.tool, profile);
        c.save()
            .context("已创建但保存绑定失败，请手动映射 / Profile created; map manually")?;
        self.notice(self.t(
            "已创建并绑定 Profile。新建及续聊生效。",
            "Profile created and mapped for new and resumed sessions.",
        ))
    }
}
