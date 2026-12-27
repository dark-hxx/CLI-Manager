//! 供应商目录与项目绑定分开保存；旧版本的本地配置引用不隐式转成托管配置。
mod codex;
mod config;
mod policy;
pub(crate) use policy::DOCUMENT_BYTES;
mod documents;
pub(crate) use config::{Layer, model_name};
mod roles;
pub(crate) use roles::{ClaudeRole, strip_one_m};
mod keys;
pub(crate) use keys::{KeyAction, ProviderKey, upgrade_keys};
mod launch;
pub(crate) mod platform;
mod profile;
#[cfg(not(target_os = "macos"))]
pub(crate) use crate::local_fs::inspect_cli_config as read_native;
#[cfg(target_os = "macos")]
pub(crate) use crate::platform::cli_config::read_native;
#[cfg(test)]
mod tests;

use crate::{
    model::{Language, Provider, Settings, Tool},
    workspace::Workspace,
};
use gpui::Context;
pub(crate) use launch::LaunchProvider;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Managed {
    pub base_url: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub allow_http: bool,
    pub model: String,
    pub website: String,
    pub category: String,
    pub notes: String,
    pub protocol: String,
    pub mapping: String,
    pub headers: String,
    pub user_agent: String,
    pub document: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub auth_document: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub claude_token: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub full_url: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub claude_roles: std::collections::BTreeMap<String, String>,
    pub use_common: bool,
    // 只保存平台保护后的密文，不能把表单的明文放进工作区快照。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<ProviderKey>,
}

pub(crate) enum KeyChange<'a> {
    Keep,
    Remove,
    Replace(&'a str),
    Selected(u64, &'a str),
}

fn native_protocol(tool: Tool) -> &'static str {
    match tool {
        Tool::Codex => "responses",
        Tool::Claude => "anthropic_messages",
        _ => "",
    }
}

impl Managed {
    pub fn new(tool: Tool) -> Self {
        Self {
            protocol: native_protocol(tool).into(),
            mapping: "{}".into(),
            headers: "{}".into(),
            use_common: true,
            ..Default::default()
        }
    }

    fn valid_key(key: &str) -> bool {
        !key.is_empty() && key.len() <= 8192 && key.bytes().all(|b| b.is_ascii_graphic())
    }

    pub(crate) fn check_endpoint(&self) -> anyhow::Result<()> {
        platform::validate_url(&self.base_url)?;
        anyhow::ensure!(
            self.allow_http || !platform::needs_http_consent(&self.base_url),
            "HTTP not authorized"
        );
        Ok(())
    }

    // 将工具和接收地址与密钥一同保护。即使有人直接修改 JSON，也不能把旧密钥发往新地址。
    fn seal(&self, tool: Tool, key: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(
            Self::valid_key(key) && !self.base_url.is_empty(),
            "Invalid key or endpoint"
        );
        self.check_endpoint()?;
        let envelope = Zeroizing::new(format!("{}\n{}\n{}", tool.command(), self.base_url, key));
        platform::protect(&envelope)
    }

    pub(crate) fn unlock(&self, tool: Tool) -> anyhow::Result<Zeroizing<String>> {
        let data = self
            .active_key()
            .map(|entry| entry.sealed.as_slice())
            .ok_or_else(|| anyhow::anyhow!("Missing provider key"))?;
        self.open_key(tool, data)
    }

    pub(crate) fn unlock_key(
        &self,
        tool: Tool,
        key: &ProviderKey,
    ) -> anyhow::Result<Zeroizing<String>> {
        self.open_key(tool, &key.sealed)
    }

    fn open_key(&self, tool: Tool, data: &[u8]) -> anyhow::Result<Zeroizing<String>> {
        self.check_endpoint()?;
        let plain = platform::unprotect(data)?;
        let prefix = format!("{}\n{}\n", tool.command(), self.base_url);
        let key = plain
            .strip_prefix(&prefix)
            .filter(|k| Self::valid_key(k))
            .ok_or_else(|| anyhow::anyhow!("Provider endpoint changed. Re-enter the key."))?;
        Ok(Zeroizing::new(key.to_owned()))
    }
}

pub(crate) fn fetch_models(
    tool: Tool,
    base_url: &str,
    draft_key: &str,
    original: Option<&Managed>,
    token: bool,
    full_url: bool,
    allow_http: bool,
) -> Result<Vec<String>, String> {
    let url = base_url.trim();
    let draft = draft_key.trim();
    if platform::validate_url(url).is_err() {
        return Err("请填写有效的 HTTP 或 HTTPS 地址 / Invalid API URL".into());
    }
    if !allow_http && platform::needs_http_consent(url) {
        return Err("请先确认此地址允许明文 HTTP / Confirm HTTP for this endpoint".into());
    }
    let stored;
    let key = if !draft.is_empty() {
        draft
    } else if let Some(old) = original.filter(|v| v.base_url == url && v.active_key().is_some()) {
        stored = old
            .unlock(tool)
            .map_err(|_| "请重新输入密钥 / Re-enter the API key")?;
        &stored
    } else {
        return Err("请填写 API 密钥 / Enter an API key".into());
    };
    let endpoint = if full_url {
        url.trim_end_matches('/')
            .strip_suffix("/v1/messages")
            .ok_or("Expected /v1/messages")?
    } else {
        url
    };
    platform::fetch_models(tool, endpoint, key, token).map_err(|e| format!("获取模型失败 / {e}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Readiness {
    InvalidReference,
    MissingEndpoint,
    MissingModel,
    MissingKey,
    Ready,
}

impl Provider {
    // 目录状态和启动前置条件共用判断，不在渲染时解密密钥或请求远端。
    pub(crate) fn readiness(&self, common: &str) -> Readiness {
        match &self.managed {
            Some(m) if m.base_url.is_empty() => Readiness::MissingEndpoint,
            Some(m) if m.source_model(self.tool, common).is_empty() => Readiness::MissingModel,
            Some(m) if m.active_key().is_none() => Readiness::MissingKey,
            None if crate::terminal::validate_target(self.tool, &self.target).is_err() => {
                Readiness::InvalidReference
            }
            _ => Readiness::Ready,
        }
    }

    pub(crate) fn ready(&self, common: &str) -> bool {
        self.readiness(common) == Readiness::Ready
    }

    pub(crate) fn summary(&self, common: &str) -> String {
        match &self.managed {
            Some(m) => [m.request_model(self.tool, common), m.base_url.clone()]
                .into_iter()
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
            None => self.target.clone(),
        }
    }

    pub(crate) fn valid_for_storage(&self, prefs: &Settings) -> bool {
        match &self.managed {
            Some(m) => {
                self.target.is_empty()
                    && m.valid_keys()
                    && m.effective(self.tool, self.id, prefs.common(self.tool), prefs.lang)
                        .is_ok()
            }
            None => !self.target.is_empty(),
        }
    }

    pub(crate) fn preview(&self, prefs: &Settings) -> Result<String, String> {
        if let Some(managed) = &self.managed {
            let config =
                managed.effective(self.tool, self.id, prefs.common(self.tool), prefs.lang)?;
            return config.preview();
        }
        let flag = if self.tool == Tool::Codex {
            "--profile"
        } else {
            "--settings"
        };
        Ok(format!(
            "{} {flag} \"{}\"",
            self.tool.command(),
            self.target
        ))
    }
}

impl Settings {
    pub(crate) fn common(&self, tool: Tool) -> &str {
        match tool {
            Tool::Codex => &self.codex_common,
            Tool::Claude => &self.claude_common,
            _ => "",
        }
    }

    pub(crate) fn update_common(&mut self, tool: Tool, common: String) -> Result<(), String> {
        self.check_common(tool, &common, None)?;
        self.assign_common(tool, common);
        Ok(())
    }
    pub(crate) fn check_common(
        &self,
        tool: Tool,
        common: &str,
        except: Option<u64>,
    ) -> Result<(), String> {
        Managed::new(tool).effective(tool, self.next_id(), common, self.lang)?;
        for item in self
            .providers
            .iter()
            .filter(|item| item.tool == tool && Some(item.id) != except)
        {
            if let Some(other) = item.managed.as_ref().filter(|v| v.use_common) {
                other.effective(tool, item.id, common, self.lang)?;
                if self.provider_in_use(item.id) && !item.ready(common) {
                    return Err(self.lang.t("项目或工作区默认依赖此模型，请先指定专属模型或解除绑定","A project or workspace default uses this model. Set a provider model or unbind first.").into());
                }
            }
        }
        Ok(())
    }

    fn assign_common(&mut self, tool: Tool, common: String) {
        match tool {
            Tool::Codex => self.codex_common = common,
            Tool::Claude => self.claude_common = common,
            _ => unreachable!(),
        }
    }

    fn put_managed(
        &mut self,
        mut item: Provider,
        common: String,
        key_change: KeyChange<'_>,
    ) -> Result<bool, String> {
        let lang = self.lang;
        let tool = item.tool;
        let Some(m) = &mut item.managed else {
            return Err("Missing provider configuration".into());
        };
        if !matches!(tool, Tool::Claude | Tool::Codex)
            || item.name.trim().is_empty()
            || item.name.len() > 512
        {
            return Err(lang.t("请填写供应商名称", "Enter a provider name").into());
        }
        if self
            .providers
            .iter()
            .any(|p| p.tool == tool && p.id != item.id && p.name.eq_ignore_ascii_case(&item.name))
        {
            return Err(lang
                .t("该工具已有同名供应商", "Provider name already in use")
                .into());
        }
        let old = if item.id == 0 {
            None
        } else {
            Some(
                self.providers
                    .iter()
                    .find(|p| p.id == item.id && p.tool == tool)
                    .and_then(|p| p.managed.as_ref())
                    .ok_or_else(|| {
                        lang.t("供应商不存在", "Provider no longer exists")
                            .to_owned()
                    })?,
            )
        };
        m.base_url = m.base_url.trim().to_owned();
        m.model = m.model.trim().to_owned();
        let id = if item.id == 0 {
            self.next_id()
        } else {
            item.id
        };
        m.effective(tool, id, &common, lang)?;
        if self.common(tool) != common {
            self.check_common(tool, &common, Some(item.id))?;
        }
        m.apply_form_keys(tool, old, key_change, lang)?;
        let ready = item.ready(&common);
        if !ready && self.provider_in_use(item.id) {
            return Err(lang
                .t(
                    "请先解除项目、工作区默认或历史会话智能命名的绑定，再清空必需配置",
                    "Unbind projects, workspace defaults or smart session titles before removing required settings",
                )
                .into());
        }
        if item.id == 0 {
            item.id = self.allocate();
            self.providers.push(item);
        } else if let Some(p) = self.providers.iter_mut().find(|p| p.id == item.id) {
            *p = item;
        }
        self.assign_common(tool, common);
        Ok(ready)
    }
}

impl Workspace {
    pub(crate) fn store_managed(
        &mut self,
        item: Provider,
        common: String,
        key_change: KeyChange<'_>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.provider_writable(cx) {
            return Err(self
                .t("工作区不可写，未保存", "Workspace is read-only")
                .into());
        }
        let creating = item.id == 0;
        let enabled = creating || self.prefs.provider_enabled(item.id);
        let ready = self.prefs.put_managed(item, common, key_change)?;
        let msg = if !enabled {
            self.t(
                "已保存，供应商仍为禁用状态",
                "Saved. Provider remains disabled.",
            )
        } else if !ready {
            self.t(
                "已保存 · 请补全地址、模型和密钥后再绑定",
                "Saved · Add URL, model and key before binding",
            )
        } else if creating {
            self.t(
                "供应商已保存，尚未绑定项目",
                "Provider saved. No project bound yet.",
            )
        } else {
            self.t("已保存，修改用于后续新会话", "Saved for new sessions")
        };
        self.save_provider_change(msg.into(), cx);
        Ok(())
    }
}
