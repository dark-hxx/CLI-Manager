mod panel;
mod proxy;
mod view;

use crate::model::{Language, Tool};
use anyhow::{Result, ensure};
pub(crate) use panel::{Mode, ProxyDraft, ProxyPanel};
use proxy::{Endpoint, Proxy};
pub(crate) use proxy::{MarketProxy, upgrade_proxy};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
pub(crate) use view::ConnectionEditor;

const HOST_LIMIT: usize = 128;
pub(crate) const PROXY_KEYS: [&str; 4] = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Connections {
    pub hosts: Vec<Host>,
    global: Proxy,
    cli: BTreeMap<String, Proxy>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Host {
    pub name: String,
    pub group: String,
    host: String,
    username: String,
    port: u16,
}

fn address(value: &str) -> bool {
    if value.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    value.len() <= 253
        && value.bytes().any(|b| b.is_ascii_alphabetic())
        && value.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

impl Host {
    fn check(&self, lang: Language) -> Result<(), &'static str> {
        if self.name.is_empty()
            || [&self.name, &self.group].iter().any(|value| {
                value.trim() != value.as_str()
                    || value.chars().count() > 64
                    || value.chars().any(char::is_control)
            })
        {
            return Err(lang.t(
                "请填写主机名称；名称和分组最多 64 字",
                "Enter a name. Name and group allow 64 characters each.",
            ));
        }
        if !address(&self.host) {
            return Err(lang.t(
                "请输入主机名、IPv4 或 IPv6 地址，不含端口或参数",
                "Enter a host name, IPv4 or IPv6 address without a port or arguments.",
            ));
        }
        if self.username.len() > 64
            || self.username.starts_with(['-', '.'])
            || !self
                .username
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        {
            return Err(lang.t(
                "用户名仅限英文字母、数字、下划线、点和短横线，不得以点或短横线开头",
                "Use letters, digits, underscore, dot or dash. Do not start with a dot or dash.",
            ));
        }
        if self.port == 0 {
            return Err(lang.t("端口范围为 1–65535", "Port must be 1–65535."));
        }
        Ok(())
    }

    pub(crate) fn args(&self) -> Result<Vec<String>> {
        self.check(Language::English).map_err(anyhow::Error::msg)?;
        let mut args = vec!["-p".into(), self.port.to_string()];
        if !self.username.is_empty() {
            args.extend(["-l".into(), self.username.clone()]);
        }
        args.push(self.host.clone());
        Ok(args)
    }
}
#[derive(Clone, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
pub enum ProjectProxy {
    #[default]
    Follow,
    System,
    Global,
    Direct,
    Custom(Endpoint),
}

impl ProjectProxy {
    pub(crate) fn valid(&self) -> bool {
        !matches!(self, Self::Custom(endpoint) if !endpoint.valid())
    }
}

impl Connections {
    pub(crate) fn host(&self, name: &str) -> Option<&Host> {
        self.hosts.iter().find(|host| host.name == name)
    }

    pub(crate) fn for_project(&self, mode: &ProjectProxy) -> Self {
        let global = match mode {
            ProjectProxy::Custom(endpoint) => Proxy::Custom(endpoint.clone()),
            ProjectProxy::Direct => Proxy::Direct,
            ProjectProxy::System => Proxy::Inherit,
            _ => self.global.clone(),
        };
        let cli = if *mode == ProjectProxy::Follow {
            self.cli.clone()
        } else {
            Default::default()
        };
        Self {
            hosts: vec![],
            global,
            cli,
        }
    }

    // 只解析用户主动粘贴的四种字段；不读取 ~/.ssh，不执行 Include、Match 或代理命令。
    fn preview_hosts(&self, raw: &str, lang: Language) -> Result<Vec<Host>, &'static str> {
        let invalid = lang.t(
            "请粘贴 OpenSSH 片段：每条需要 Host 和 HostName，仅可另含 User、Port。不要复制凭据或其他指令。",
            "Paste OpenSSH entries with Host and HostName, optionally User and Port. Omit credentials and all other directives.",
        );
        if raw.len() > 64 * 1024 {
            return Err(lang.t("粘贴内容超过 64 KiB", "Clipboard text exceeds 64 KiB."));
        }
        let mut hosts = Vec::new();
        let mut names: HashSet<_> = self.hosts.iter().map(|h| h.name.to_lowercase()).collect();
        let mut port_set = false;
        for line in raw.trim_start_matches('\u{feff}').lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut words = line.split_ascii_whitespace();
            let directive = words.next().ok_or(invalid)?.to_ascii_lowercase();
            let value = words.next().ok_or(invalid)?;
            if words.next().is_some() {
                return Err(invalid);
            }
            if directive == "host" {
                if !value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                {
                    return Err(invalid);
                }
                if names.len() >= HOST_LIMIT || !names.insert(value.to_lowercase()) {
                    return Err(lang.t(
                        "主机重名或超过 128 台，未导入",
                        "Duplicate host or 128-host limit exceeded. Nothing imported.",
                    ));
                }
                hosts.push(Host {
                    name: value.into(),
                    host: String::new(),
                    username: String::new(),
                    group: String::new(),
                    port: 22,
                });
                port_set = false;
                continue;
            }
            let item = hosts.last_mut().ok_or(invalid)?;
            match directive.as_str() {
                "hostname" if item.host.is_empty() => item.host = value.into(),
                "user" if item.username.is_empty() => item.username = value.into(),
                "port" if !port_set && value.bytes().all(|c| c.is_ascii_digit()) => {
                    item.port = value.parse().map_err(|_| invalid)?;
                    port_set = true;
                }
                _ => return Err(invalid),
            }
        }
        if hosts.is_empty() {
            return Err(invalid);
        }
        for item in &hosts {
            item.check(lang)?;
        }
        Ok(hosts)
    }

    pub(crate) fn valid(&self) -> bool {
        let mut names = HashSet::new();
        self.hosts.len() <= HOST_LIMIT
            && self.hosts.iter().all(|host| {
                host.check(Language::English).is_ok() && names.insert(host.name.to_lowercase())
            })
            && self.global.valid()
            && self.cli.iter().all(|(id, rule)| {
                Tool::CLIS.iter().any(|t| t.proxy_id() == id)
                    && !matches!(rule, Proxy::Disabled(_))
                    && rule.valid()
            })
    }

    fn rule(&self, tool: Option<Tool>) -> &Proxy {
        match tool {
            None => &self.global,
            Some(tool) => self.cli.get(tool.proxy_id()).unwrap_or(&Proxy::Inherit),
        }
    }

    fn effective(&self, tool: Tool) -> &Proxy {
        match self.rule(Some(tool)) {
            Proxy::Inherit => &self.global,
            rule => rule,
        }
    }

    pub(crate) fn apply(&self, tool: Tool, env: &mut HashMap<String, String>) -> Result<()> {
        if matches!(tool, Tool::Ssh | Tool::CustomShell(_)) {
            return Ok(());
        }
        self.apply_rule(
            tool,
            env,
            !cfg!(windows) || matches!(tool, Tool::GitBash | Tool::Wsl),
        )
    }

    pub(crate) fn apply_rule(
        &self,
        tool: Tool,
        env: &mut HashMap<String, String>,
        case_sensitive: bool,
    ) -> Result<()> {
        let proxy = self.effective(tool);
        ensure!(proxy.valid(), "Invalid CLI proxy settings");
        // 传入的是项目显式环境；Windows 忽略键名大小写。重复键不得随机决定优先级。
        let mut explicit = [const { None }; PROXY_KEYS.len()];
        for (name, value) in env.iter() {
            if let Some(index) = PROXY_KEYS.iter().position(|k| name.eq_ignore_ascii_case(k)) {
                ensure!(
                    explicit[index].is_none(),
                    "Duplicate project proxy variable"
                );
                explicit[index] = Some(value.clone());
            }
        }
        let rule = match proxy {
            Proxy::Inherit | Proxy::Disabled(_) => None,
            Proxy::Direct => Some((String::new(), String::new())),
            Proxy::Custom(endpoint) => Some((endpoint.full_url()?, proxy::merge(&endpoint.bypass))),
        };
        for (index, key) in PROXY_KEYS.into_iter().enumerate() {
            let value = if let Some(manual) = &explicit[index] {
                // Unix programs disagree about casing. Override inherited values
                // of both spellings, even when there is no global proxy rule.
                if !case_sensitive || cfg!(windows) {
                    continue;
                }
                manual
            } else if let Some((url, bypass)) = &rule {
                if index == 3 { bypass } else { url }
            } else {
                continue;
            };
            env.insert(key.into(), value.clone());
            if case_sensitive {
                env.insert(key.to_ascii_lowercase(), value.clone());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn assigned_host_roundtrips_and_missing_reference_is_rejected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("workspace.json");
        let mut prefs = crate::model::Settings::default();
        let id = prefs.select(dir.path().to_owned());
        prefs.project_mut(id).unwrap().ssh = Some("demo".into());
        assert!(prefs.save(&file).is_err());
        prefs.connections.hosts.push(Host {
            name: "demo".into(),
            group: "local".into(),
            host: "example.invalid".into(),
            username: String::new(),
            port: 22,
        });
        prefs.save(&file)?;
        let reopened = crate::model::Settings::load(&file)?;
        let item = reopened.project(id).unwrap();
        assert_eq!(item.default_app(), Some(Tool::Ssh));
        assert_eq!(
            reopened
                .connections
                .host(item.ssh.as_ref().unwrap())
                .unwrap()
                .args()?,
            ["-p", "22", "example.invalid"]
        );
        Ok(())
    }

    use super::*;

    fn sample_host() -> Host {
        Host {
            name: "开发".into(),
            group: "本地测试".into(),
            host: "example.invalid".into(),
            username: "test-user".into(),
            port: 2222,
        }
    }

    #[test]
    fn ssh_arguments_are_separate_and_validated_at_launch() {
        let mut host = sample_host();
        assert_eq!(
            host.args().unwrap(),
            ["-p", "2222", "-l", "test-user", "example.invalid"]
        );
        host.username.clear();
        host.host = "::1".into();
        assert_eq!(host.args().unwrap(), ["-p", "2222", "::1"]);
        for bad in [
            "-bad",
            "user@host",
            "bad arg",
            "x\nz",
            "127.0.0.1:22",
            "a..b",
            "bad;arg",
        ] {
            host.host = bad.into();
            assert!(host.args().is_err());
        }
        host.host = "localhost".into();
        for bad in ["-v", "a b", "a@b", "$USER", "x;y"] {
            host.username = bad.into();
            assert!(host.args().is_err());
        }
        let mut settings = Connections {
            hosts: vec![sample_host()],
            ..Default::default()
        };
        let bytes = serde_json::to_vec(&settings).unwrap();
        let restored: Connections = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.hosts, settings.hosts);
        settings.hosts.push(sample_host());
        assert!(!settings.valid());
    }

    #[test]
    fn marketplace_only_uses_the_saved_global_proxy() -> Result<()> {
        let mut settings = Connections::default();
        let endpoint = Endpoint {
            url: "socks5h://127.0.0.1:8080".into(),
            bypass: "test.local;localhost".into(),
            ..Default::default()
        };
        settings.cli.insert("codex".into(), Proxy::Direct);
        assert!(settings.market_proxy().resolve()?.is_none());
        settings.global = Proxy::Custom(endpoint.clone());
        let snapshot = settings.market_proxy();
        settings.global = Proxy::Disabled(endpoint.clone());
        assert!(settings.market_proxy().resolve()?.is_none());
        let (url, bypass) = snapshot.resolve()?.unwrap();
        assert_eq!(*url, endpoint.url);
        assert_eq!(bypass, "localhost,127.0.0.1,::1,test.local");
        settings.global = Proxy::Direct;
        assert_eq!(settings.market_proxy().resolve()?.unwrap().1, "*");
        settings.global = Proxy::Custom(Endpoint::default());
        assert!(settings.market_proxy().resolve().is_err());
        Ok(())
    }

    #[test]
    fn explicit_variables_override_cli_then_global_in_new_terminals() {
        let mut settings = Connections::default();
        let mut env = HashMap::new();
        settings.apply(Tool::Codex, &mut env).unwrap();
        assert!(env.is_empty());
        settings.global = Proxy::Custom(Endpoint {
            url: "http://127.0.0.1:9000".into(),
            bypass: "localhost".into(),
            ..Default::default()
        });
        settings.cli.insert("codex".into(), Proxy::Direct);
        settings.apply(Tool::Cmd, &mut env).unwrap();
        assert_eq!(env["HTTP_PROXY"], "http://127.0.0.1:9000");
        env.clear();
        settings.apply(Tool::Codex, &mut env).unwrap();
        assert_eq!(env["HTTP_PROXY"], "");
        assert_eq!(env["NO_PROXY"], "");
        let mut env = HashMap::from([("https_proxy".into(), "http://localhost:1080".into())]);
        settings.apply(Tool::Claude, &mut env).unwrap();
        assert_eq!(env["ALL_PROXY"], "http://127.0.0.1:9000");
        assert_eq!(env["NO_PROXY"], "localhost,127.0.0.1,::1");
        assert_eq!(env["https_proxy"], "http://localhost:1080");
        assert_eq!(
            env.get("HTTPS_PROXY"),
            (!cfg!(windows)).then_some(&env["https_proxy"])
        );
        env.insert("HTTPS_PROXY".into(), "duplicate".into());
        assert!(settings.apply(Tool::Claude, &mut env).is_err());
    }

    #[test]
    fn proxy_endpoints_reject_credentials_and_non_authority_parts() {
        let endpoint = |raw: &str| {
            Endpoint {
                url: raw.into(),
                ..Default::default()
            }
            .valid()
        };
        for raw in [
            "https://proxy.invalid",
            "http://127.0.0.1:8000",
            "socks5://localhost:1080",
            "socks5://localhost",
            "http://[::1]:8000/",
        ] {
            assert!(endpoint(raw));
        }
        for raw in [
            "http://@localhost",
            "http://user:example@localhost:3128",
            "http://example.invalid:0",
            "http://proxy.invalid/a",
            "http://proxy.invalid/?q",
            "https://proxy.invalid#part",
            "file:///a",
            "http://bad\nname",
            "http://localhost:/",
        ] {
            assert!(!endpoint(raw));
        }
    }
}
