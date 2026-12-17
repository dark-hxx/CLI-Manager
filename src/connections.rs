//! SSH 主机只保存连接地址。代理仅注入新建本机内置终端，不改系统或父进程环境。
mod endpoint;
mod proxy;
mod proxy_page;
mod view;

use crate::model::{Language, Tool};
use anyhow::Result;
use proxy::{Proxy, merge_no_proxy, validate_proxy};
pub(crate) use proxy_page::ProxyPage;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
pub(crate) use view::ConnectionEditor;

const HOST_LIMIT: usize = 128;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Connections {
    pub hosts: Vec<Host>,
    global: Proxy,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    global_disabled: bool,
    // 停用且尚未填写地址时也可预先保存 NO_PROXY；有地址后随端点存储。
    #[serde(skip_serializing_if = "String::is_empty")]
    pending_bypass: String,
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

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
pub enum ProjectProxy {
    #[default]
    Follow,
    System,
    Global,
    Direct,
}

impl Connections {
    pub(crate) fn host(&self, name: &str) -> Option<&Host> {
        self.hosts.iter().find(|host| host.name == name)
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
            && (self.pending_bypass.is_empty()
                || (matches!(self.global, Proxy::Inherit)
                    && proxy::valid_bypass(&self.pending_bypass)))
            && self
                .cli
                .iter()
                .all(|(id, rule)| Tool::CLIS.iter().any(|t| t.proxy_id() == id) && rule.valid())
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
}
