//! Only the host handles provider credentials. Import creates Core profiles,
//! never a project binding or a change to a running session.
use crate::{App, Client, View, clean, core::key, local, sdk};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::collections::HashSet;

const LIMIT: usize = 12;
const VERIFY: &str =
    "无法核实导入结果，请检查内核配置，勿重复导入 / Check Core profiles before retrying";

pub(crate) struct Pending {
    tool: String,
    backend: String,
}

fn profiles<'a>(info: &'a Value, tool: &str) -> Option<&'a Vec<Value>> {
    info["agents"]
        .as_array()?
        .iter()
        .find(|a| a["id"] == tool)?["profiles"]
        .as_array()
}

fn names(items: &[Value]) -> Option<Vec<String>> {
    items
        .iter()
        .map(|p| {
            let name = p["name"].as_str()?;
            (!name.trim().is_empty() && name.len() <= 256 && clean(name, 259) == name)
                .then(|| name.to_owned())
        })
        .collect()
}

impl App {
    pub(crate) fn import_card(&self, info: &Value, live: &mut sdk::Live) -> View {
        let mut card = View::new(
            self.t("供应商管理", "Provider library"),
            self.t(
                "将选中的本地供应商导入内核，不切换项目配置。",
                "Import selected providers without changing project settings.",
            ),
        );
        for (tool, label) in [("codex", "Codex"), ("claude", "Claude")] {
            card.0.body.push_str(&format!("\n{label} · "));
            let Some(items) = profiles(info, tool) else {
                card.0
                    .body
                    .push_str(self.t("配置不可用", "Profiles unavailable"));
                continue;
            };
            let used = items.len();
            let free = LIMIT.saturating_sub(used);
            card.0.body.push_str(&format!(
                "{used}/{LIMIT} · {} {free}",
                self.t("剩余", "Free slots")
            ));
            if used > LIMIT {
                continue;
            }
            let Some(existing) = names(items) else {
                card.0
                    .body
                    .push_str(self.t(" · 请核对配置名称", " · Check profile names"));
                continue;
            };
            live.profile_names.insert(tool.into(), existing);
            if free > 0 {
                card = card.confirm(
                    format!("workspace.import.{tool}"),
                    format!("{} {label}", self.t("导入", "Import")),
                );
            }
        }
        card
    }

    pub(crate) fn begin_import(
        &mut self,
        tool: &str,
        current: Option<local::LocalCore>,
    ) -> Result<sdk::Reply> {
        ensure!(matches!(tool, "codex" | "claude"), "Unsupported tool");
        let c = Client::load()?.context("Connect to Core first")?;
        let core = current.context("本机内核不可用 / Local Core unavailable")?;
        ensure!(
            Some(&core) == self.detected.as_ref() && core.can_authorize() && core.base == c.base,
            "需已核验的本机内核 / Verified local Core required"
        );
        let info = c.info()?;
        let items = profiles(&info, tool).context("配置不可用 / Profiles unavailable")?;
        ensure!(items.len() < LIMIT, "内核配置已满 / No profile slots left");
        self.importing = Some(Pending {
            tool: tool.into(),
            backend: c.backend.clone(),
        });
        Ok(sdk::Reply::ImportProfile {
            base: c.base,
            backend_id: c.backend,
            token: c.token,
        })
    }

    pub(crate) fn finish_import(&mut self, result: sdk::ProfileResult) -> Result<View> {
        let pending = self.importing.take().context("Stale operation")?;
        let c = Client::load()?.context(VERIFY)?;
        ensure!(pending.backend == c.backend, "内核已切换 / Core changed");
        let info = c.info().context(VERIFY)?;
        let message = self.import_result(&pending.tool, &info, result)?;
        self.notice(&message)
    }

    fn import_result(
        &self,
        tool: &str,
        info: &Value,
        result: sdk::ProfileResult,
    ) -> Result<String> {
        let mut ids = result.profiles;
        if let Some(profile) = result.profile {
            ids.push(profile);
        }
        if ids.is_empty() {
            anyhow::bail!("{}", result.error.as_deref().unwrap_or(VERIFY))
        }
        let items = profiles(info, tool).context(VERIFY)?;
        let mut seen = HashSet::new();
        ensure!(
            ids.len() <= LIMIT
                && ids.iter().all(|id| {
                    seen.insert(id)
                        && items
                            .iter()
                            .any(|p| key(&p["id"]).ok() == Some(id.as_str()))
                }),
            VERIFY
        );
        let mut message = if self.english {
            format!(
                "Imported {} {tool} profiles. Project settings unchanged.",
                ids.len()
            )
        } else {
            format!("已导入 {} 个 {tool} 配置，项目配置未切换。", ids.len())
        };
        if let Some(err) = result.error {
            message.push_str(&format!(" · {}", clean(&err, 170)));
        }
        Ok(message)
    }
}

#[test]
fn verified_core_offers_import_without_project_and_only_exposes_names() {
    let app = App::default();
    assert!(app.project.is_none());
    let full: Vec<_> = (0..LIMIT)
        .map(|i| serde_json::json!({"name":format!("p{i}")}))
        .collect();
    let info = serde_json::json!({"agents":[
        {"id":"codex","profiles":[{"name":"FarDock · Example","env":[{"value":"secret"}]}]},
        {"id":"claude","profiles":full}
    ]});
    let mut live = sdk::Live::default();
    let card = app.import_card(&info, &mut live);
    assert_eq!(card.0.actions.len(), 1);
    assert_eq!(card.0.actions[0].id, "workspace.import.codex");
    assert!(card.0.actions[0].confirm);
    assert!(card.0.body.contains("12/12"));
    assert_eq!(live.profile_names["codex"], ["FarDock · Example"]);
    assert!(!serde_json::to_string(&live).unwrap().contains("secret"));
}

#[test]
fn import_acknowledges_verified_results_without_mapping() {
    let app = App::default();
    let info = serde_json::json!({"agents":[{"id":"codex","profiles":[{"id":"a"},{"id":"b"}]}]});
    let result = |value| serde_json::from_value(value).unwrap();
    let success = result(serde_json::json!({"profiles":["a","b"],"error":"partial failure"}));
    let msg = app.import_result("codex", &info, success).unwrap();
    assert!(msg.contains("2 个") && msg.contains("partial failure"));
    assert!(
        app.import_result("codex", &info, result(serde_json::json!({"profile":"a"})))
            .is_ok()
    );
    for ids in [vec!["a", "a"], vec!["a", "missing"], vec![]] {
        assert!(
            app.import_result("codex", &info, result(serde_json::json!({"profiles":ids})))
                .is_err()
        );
    }
}
