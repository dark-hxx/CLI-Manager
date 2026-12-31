use super::{Connections, Language, ProjectProxy, Tool};
use crate::{model::Settings, provider::platform};
use anyhow::{Result, ensure};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};
use url::Url;

pub(super) const SCHEMES: [&str; 4] = ["http", "https", "socks5", "socks5h"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub(super) url: String,
    pub(super) bypass: String,
    #[serde(default, alias = "auth", skip_serializing_if = "Vec::is_empty")]
    pub(super) sealed: Vec<u8>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) enum Proxy {
    #[default]
    Inherit,
    Direct,
    Custom(Endpoint),
    Disabled(Endpoint),
}

// A marketplace job snapshots only the global rule, never SSH hosts or per-agent
// overrides. Credentials remain sealed until an actual download on a worker.
#[derive(Default)]
pub(crate) struct MarketProxy(Proxy);

impl Connections {
    pub(crate) fn market_proxy(&self) -> MarketProxy {
        MarketProxy(self.global.clone())
    }
}

impl MarketProxy {
    pub(crate) fn resolve(&self) -> Result<Option<(zeroize::Zeroizing<String>, String)>> {
        let (address, bypass) = match &self.0 {
            Proxy::Inherit | Proxy::Disabled(_) => return Ok(None),
            Proxy::Direct => (String::new(), "*".into()),
            Proxy::Custom(endpoint) => (
                endpoint.full_url().map_err(|_| {
                    anyhow::anyhow!(
                        "无法读取全局代理，请检查代理配置 / Check the global proxy settings"
                    )
                })?,
                merge(&endpoint.bypass),
            ),
        };
        Ok(Some((zeroize::Zeroizing::new(address), bypass)))
    }
}

impl Proxy {
    pub(super) fn valid(&self) -> bool {
        match self {
            Self::Disabled(endpoint) if endpoint.url.is_empty() => {
                endpoint.sealed.is_empty() && valid_bypass(&endpoint.bypass)
            }
            Self::Custom(endpoint) | Self::Disabled(endpoint) => endpoint.valid(),
            _ => true,
        }
    }
}

pub(crate) fn upgrade_proxy(raw: &mut serde_json::Value) -> Result<()> {
    let Some(data) = raw
        .get_mut("connections")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return Ok(());
    };
    if let Some(rules) = data
        .get_mut("cli")
        .and_then(serde_json::Value::as_object_mut)
        && let Some(rule) = rules.remove(Tool::DeepSeek.command())
    {
        ensure!(
            rules
                .insert(Tool::DeepSeek.proxy_id().into(), rule)
                .is_none(),
            "Duplicate DeepSeek proxy rule"
        );
    }
    let disabled = data
        .remove("global_disabled")
        .map(serde_json::from_value::<bool>)
        .transpose()?
        .unwrap_or_default();
    let pending = data
        .remove("pending_bypass")
        .map(serde_json::from_value::<String>)
        .transpose()?
        .unwrap_or_default();
    if disabled || !pending.is_empty() {
        let rule = data
            .remove("global")
            .map(serde_json::from_value::<Proxy>)
            .transpose()?
            .unwrap_or_default();
        let endpoint = match rule {
            Proxy::Custom(endpoint) if disabled && pending.is_empty() => endpoint,
            Proxy::Inherit => Endpoint {
                bypass: pending,
                ..Default::default()
            },
            _ => anyhow::bail!("Invalid disabled global proxy"),
        };
        data.insert(
            "global".into(),
            serde_json::to_value(Proxy::Disabled(endpoint))?,
        );
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Issue {
    Host,
    Port,
    Invalid,
    Auth,
    Refused,
    Timeout,
    Connect,
}

impl Issue {
    pub(super) fn message(self, lang: Language) -> &'static str {
        match self {
            Self::Host => lang.t(
                "请输入代理服务器地址（主机名或 IP）。",
                "Enter a proxy hostname or IP address.",
            ),
            Self::Port => lang.t(
                "请输入有效端口（1–65535）。",
                "Enter a valid port (1–65535).",
            ),
            Self::Invalid => lang.t(
                "代理配置格式无效，请检查地址、认证或绕过列表。",
                "Check the proxy address, authentication and bypass list.",
            ),
            Self::Auth => lang.t(
                "无法保护或读取认证信息，请重新填写。",
                "Could not protect or read credentials. Re-enter them.",
            ),
            Self::Refused => lang.t(
                "代理端口拒绝连接，请确认端口监听状态。",
                "Connection refused. Check the proxy port.",
            ),
            Self::Timeout => lang.t(
                "连接代理超时，请检查代理服务是否已启动。",
                "Connection timed out. Check the proxy service.",
            ),
            Self::Connect => lang.t("代理连接失败。", "Could not connect to the proxy."),
        }
    }
}

pub(super) fn merge(raw: &str) -> String {
    let mut seen = HashSet::new();
    ["localhost", "127.0.0.1", "::1"]
        .into_iter()
        .chain(raw.split(|ch: char| ch == ',' || ch == ';' || ch.is_whitespace()))
        .filter(|item| !item.is_empty() && seen.insert(item.to_lowercase()))
        .collect::<Vec<_>>()
        .join(",")
}

fn valid_bypass(raw: &str) -> bool {
    raw.len() <= 4096
        && !raw
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
}

fn invalid(ch: char) -> bool {
    ch.is_whitespace() || ch.is_control()
}

#[derive(Default, Clone, PartialEq, Eq)]
pub(super) struct Parts {
    pub scheme: &'static str,
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: String,
    pub bypass: String,
}

impl Parts {
    pub(super) fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if raw.chars().any(invalid) || !raw.contains("://") || raw.len() > 16384 {
            return None;
        }
        let parsed = Url::parse(raw).ok()?;
        let scheme = *SCHEMES.iter().find(|&&item| parsed.scheme() == item)?;
        let port = parsed.port_or_known_default().unwrap_or(1080);
        if port == 0 {
            return None;
        }
        let decode = |value: &str| {
            percent_decode_str(value)
                .decode_utf8()
                .ok()
                .map(|text| text.into_owned())
        };
        let parts = Self {
            scheme,
            host: parsed.host_str()?.trim_matches(['[', ']']).into(),
            port: port.to_string(),
            user: decode(parsed.username())?,
            password: decode(parsed.password().unwrap_or_default())?,
            bypass: String::new(),
        };
        parts.address().ok()?;
        Some(parts)
    }

    pub(super) fn address(&self) -> Result<String, Issue> {
        let host = self.host.trim();
        if host.is_empty() {
            return Err(Issue::Host);
        }
        let port = self
            .port
            .parse::<u16>()
            .ok()
            .filter(|&value| value != 0)
            .ok_or(Issue::Port)?;
        if host.chars().any(invalid)
            || host.contains(['/', '@', '?', '#', '\\', '%'])
            || self.user.chars().any(invalid)
            || self.password.chars().any(char::is_control)
            || !valid_bypass(&self.bypass)
            || !SCHEMES.contains(&self.scheme)
        {
            return Err(Issue::Invalid);
        }
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        let parsed =
            Url::parse(&format!("{}://{host}:{port}", self.scheme)).map_err(|_| Issue::Invalid)?;
        let url = parsed.as_str().trim_end_matches('/');
        if url.len() > 4096 || parsed.host_str().is_none() || url.contains('%') {
            return Err(Issue::Invalid);
        }
        Ok(url.into())
    }

    pub(super) fn has_auth(&self) -> bool {
        !self.user.is_empty() || !self.password.is_empty()
    }

    fn authenticated(&self) -> Result<String, Issue> {
        let mut url = self.address()?;
        if self.has_auth() {
            const AUTH: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
                .remove(b'.')
                .remove(b'-')
                .remove(b'_')
                .remove(b'~');
            let encode = |raw: &str| utf8_percent_encode(raw, AUTH).to_string();
            let mut auth = encode(&self.user);
            if !self.password.is_empty() {
                auth.push(':');
                auth.push_str(&encode(&self.password));
            }
            auth.push('@');
            url.insert_str(self.scheme.len() + 3, &auth);
        }
        if url.len() > 16384 {
            return Err(Issue::Invalid);
        }
        Ok(url)
    }

    pub(super) fn seal(&self) -> Result<Endpoint, Issue> {
        let url = self.address()?;
        let sealed = if self.has_auth() {
            platform::protect(&format!("proxy\n{}", self.authenticated()?))
                .map_err(|_| Issue::Auth)?
        } else {
            Vec::new()
        };
        Ok(Endpoint {
            url,
            sealed,
            bypass: self.bypass.trim().into(),
        })
    }
}

impl Endpoint {
    pub(super) fn valid(&self) -> bool {
        let raw = &self.url;
        let Some((_, authority)) = raw.split_once("://") else {
            return false;
        };
        let authority = authority.strip_suffix('/').unwrap_or(authority);
        raw.len() <= 4096
            && !authority.ends_with(':')
            && !authority.contains(['/', '\\', '@', '?', '#', '%'])
            && !raw.chars().any(invalid)
            && Parts::parse(raw).is_some()
            && valid_bypass(&self.bypass)
            && self.sealed.len() <= 32768
    }

    pub(super) fn full_url(&self) -> Result<String> {
        ensure!(self.valid(), "Invalid proxy endpoint");
        if self.sealed.is_empty() {
            return Ok(self.url.clone());
        }
        let secret = platform::unprotect(&self.sealed)?;
        if let Some(raw) = secret
            .strip_prefix("CLI-Manager proxy v1\n")
            .or_else(|| secret.strip_prefix("FarDock proxy v1\n"))
        {
            let (scheme, authority) = raw
                .split_once("://")
                .ok_or_else(|| anyhow::anyhow!("Invalid proxy credentials"))?;
            let (credentials, host) = authority
                .trim_end_matches('/')
                .split_once('@')
                .ok_or_else(|| anyhow::anyhow!("Missing proxy credentials"))?;
            ensure!(
                !credentials.is_empty()
                    && !credentials.contains(['/', '\\', '?', '#'])
                    && !raw.chars().any(invalid)
                    && format!("{}://{host}", scheme.to_ascii_lowercase()) == self.url,
                "Proxy credentials do not match endpoint"
            );
            return Ok(raw.into());
        }
        let raw = secret
            .strip_prefix("proxy\n")
            .ok_or_else(|| anyhow::anyhow!("Invalid proxy credentials"))?;
        let parts =
            Parts::parse(raw).ok_or_else(|| anyhow::anyhow!("Invalid proxy credentials"))?;
        ensure!(
            parts.address().as_ref() == Ok(&self.url)
                && parts.authenticated().as_deref() == Ok(raw),
            "Proxy credentials do not match endpoint"
        );
        Ok(raw.into())
    }
}

impl Settings {
    pub(crate) fn strip_proxy_credentials(&mut self) {
        for rule in self
            .connections
            .cli
            .values_mut()
            .chain([&mut self.connections.global])
        {
            if let Proxy::Custom(endpoint) | Proxy::Disabled(endpoint) = rule {
                endpoint.sealed.clear();
            }
        }
        for project in &mut self.projects {
            if let ProjectProxy::Custom(endpoint) = &mut project.proxy {
                endpoint.sealed.clear();
            }
        }
    }
}

impl Connections {
    pub(crate) fn for_launch(
        &self,
        mode: &ProjectProxy,
        tool: Tool,
        startup: Option<&str>,
    ) -> Self {
        let mut selected = self.for_project(mode);
        if tool.is_shell()
            && let Some(agent) = startup.and_then(startup_agent)
        {
            selected.global = selected.effective(agent).clone();
            selected.cli.clear();
        }
        selected
    }
}

pub(super) fn startup_agent(command: &str) -> Option<Tool> {
    let mut quote = None;
    command
        .split(|ch| {
            if quote == Some(ch) {
                quote = None;
            } else if quote.is_none() && matches!(ch, '\'' | '"') {
                quote = Some(ch);
            }
            quote.is_none() && matches!(ch, '\r' | '\n' | ';' | '&' | '|')
        })
        .find_map(|part| {
            let part = part.trim();
            let program = match part.chars().next()? {
                quote @ ('\'' | '"') => part[1..].split_once(quote)?.0,
                _ => part.split_ascii_whitespace().next()?,
            };
            let file = program.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
            let name = [".cmd", ".exe", ".bat", ".ps1"]
                .into_iter()
                .find_map(|ext| file.strip_suffix(ext))
                .unwrap_or(&file);
            if matches!(name, "dst" | "dsh" | "deepseek-harness-tui") {
                return Some(Tool::DeepSeek);
            }
            Tool::CLIS
                .into_iter()
                .find(|tool| tool.command() == name || tool.proxy_id() == name)
        })
}

pub(super) fn test_connection(host: &str, port: u16) -> Result<u128, Issue> {
    let start = Instant::now();
    let timeout = Duration::from_secs(3);
    let addresses = (host, port).to_socket_addrs().map_err(|_| Issue::Connect)?;
    let mut failure = Issue::Connect;
    for address in addresses {
        let left = timeout.checked_sub(start.elapsed()).ok_or(Issue::Timeout)?;
        match TcpStream::connect_timeout(&address, left) {
            Ok(_) => return Ok(start.elapsed().as_millis()),
            Err(error) => {
                failure = match error.kind() {
                    std::io::ErrorKind::ConnectionRefused => Issue::Refused,
                    std::io::ErrorKind::TimedOut => Issue::Timeout,
                    _ => Issue::Connect,
                }
            }
        }
    }
    Err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashMap, net::TcpListener};

    #[test]
    fn merged_proxy_formats_preserve_disabled_rules_and_agent_ids() -> Result<()> {
        for (version, agent) in [(9, "dsh-tui"), (10, "deepseek-harness")] {
            let mut raw = serde_json::to_value(Settings::default())?;
            raw["version"] = version.into();
            raw["connections"] = serde_json::json!({"cli": { (agent): "Direct" }});
            if version == 10 {
                raw["connections"]["global_disabled"] = true.into();
                raw["connections"]["global"] = serde_json::json!({"Custom": {"url":"http://example.invalid:8080", "bypass":"test", "auth":[1,2]}});
            }
            let settings = Settings::from_bytes(&serde_json::to_vec(&raw)?)?;
            let saved = Settings::from_bytes(&serde_json::to_vec(&settings)?)?;
            assert!(matches!(
                saved.connections.rule(Some(Tool::DeepSeek)),
                Proxy::Direct
            ));
            if version == 10 {
                assert!(
                    matches!(saved.connections.global, Proxy::Disabled(endpoint) if endpoint.sealed == [1, 2] && endpoint.bypass == "test")
                );
            }
        }
        assert_eq!(startup_agent("cd dir && dsh --help"), Some(Tool::DeepSeek));
        assert_eq!(startup_agent("echo 'cmd; codex'"), None);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn legacy_auth_stays_bound_to_its_endpoint() -> Result<()> {
        let raw = "http://sample:demo%20value@example.invalid:8080";
        let mut endpoint = Endpoint {
            url: "http://example.invalid:8080".into(),
            sealed: platform::protect(&format!("CLI-Manager proxy v1\n{raw}"))?,
            ..Default::default()
        };
        assert_eq!(endpoint.full_url()?, raw);
        endpoint.url = "http://other.invalid:8080".into();
        assert!(endpoint.full_url().is_err());
        Ok(())
    }

    #[test]
    fn structured_proxy_parts_and_loopback_protection() {
        for (raw, port) in [
            ("https://example.org", "443"),
            ("http://localhost", "80"),
            ("socks5h://[::1]", "1080"),
            ("socks5://localhost:1729", "1729"),
        ] {
            let parts = Parts::parse(raw).unwrap();
            assert_eq!(parts.port, port);
            assert!(parts == Parts::parse(&parts.address().unwrap()).unwrap());
        }
        let mut parts = Parts::parse("socks5h://a%40b:p%20%3A%2F%25@[::1]:4711").unwrap();
        assert_eq!(parts.host, "::1");
        assert_eq!(
            parts.authenticated().unwrap(),
            "socks5h://a%40b:p%20%3A%2F%25@[::1]:4711"
        );
        assert_eq!(parts.address().unwrap(), "socks5h://[::1]:4711");
        parts.host = "host/path".into();
        assert_eq!(parts.address(), Err(Issue::Invalid));
        parts.host = "host".into();
        for port in ["", "0", "65536", "8080x"] {
            parts.port = port.into();
            assert_eq!(parts.address(), Err(Issue::Port));
        }
        for raw in [
            "ftp://host",
            "http://host:0",
            "http://bad host",
            "socks5://a%20b@host",
            "http://a:%00@host",
        ] {
            assert!(Parts::parse(raw).is_none());
        }
        assert_eq!(
            merge("LOCALHOST ; .intra, .INTRA 127.0.0.1;::1;*.local"),
            "localhost,127.0.0.1,::1,.intra,*.local"
        );
    }

    #[test]
    fn proxy_test_only_opens_tcp_and_reports_refusal() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(test_connection("127.0.0.1", port).is_ok());
        let (mut connection, _) = listener.accept().unwrap();
        assert_eq!(
            std::io::Read::read(&mut connection, &mut [0; 1]).unwrap(),
            0
        );
        drop(listener);
        assert!(matches!(
            test_connection("127.0.0.1", port),
            Err(Issue::Refused | Issue::Timeout)
        ));
    }

    #[test]
    fn proxy_precedence_follows_actual_agent_and_preserves_explicit_keys() -> Result<()> {
        let global = Endpoint {
            url: "http://localhost:1234".into(),
            ..Default::default()
        };
        let agent = Endpoint {
            url: "https://localhost:2345".into(),
            ..Default::default()
        };
        let mut settings = Connections {
            global: Proxy::Custom(global.clone()),
            ..Default::default()
        };
        settings.cli.insert(
            Tool::DeepSeek.proxy_id().into(),
            Proxy::Custom(agent.clone()),
        );
        let selected =
            settings.for_launch(&ProjectProxy::Follow, Tool::Wsl, Some("dsh-tui --help"));
        let mut env = HashMap::new();
        selected.apply(Tool::Wsl, &mut env)?;
        assert_eq!(env["http_proxy"], agent.url);
        assert_eq!(env["HTTPS_PROXY"], agent.url);
        let mut env = HashMap::from([("https_proxy".into(), "manual".into())]);
        settings
            .for_project(&ProjectProxy::Direct)
            .apply(Tool::DeepSeek, &mut env)?;
        assert_eq!(env["https_proxy"], "manual");
        assert_eq!(env["HTTP_PROXY"], "");
        assert_eq!(
            env.get("HTTPS_PROXY"),
            (!cfg!(windows)).then_some(&env["https_proxy"])
        );
        settings.global = Proxy::Disabled(global);
        let mut env = HashMap::new();
        settings.apply(Tool::Cmd, &mut env)?;
        assert!(env.is_empty());
        assert!(settings.valid());
        Ok(())
    }

    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    #[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
    fn proxy_auth_roundtrip_and_backup_redaction_for_all_scopes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("workspace.json");
        let mut settings = Settings::default();
        let id = settings.select(dir.path().to_owned());
        let raw = "socks5h://demo-user:private%40test@localhost:1081";
        let mut parts = Parts::parse(raw).unwrap();
        parts.bypass = "test.local".into();
        let endpoint = parts.seal().unwrap();
        settings.connections.global = Proxy::Disabled(endpoint.clone());
        settings
            .connections
            .cli
            .insert("codex".into(), Proxy::Custom(endpoint.clone()));
        settings.project_mut(id).unwrap().proxy = ProjectProxy::Custom(endpoint.clone());
        settings.save(&file)?;
        let json = std::fs::read_to_string(&file)?;
        assert!(!json.contains("demo-user") && !json.contains("private%40test"));
        let mut saved = Settings::load(&file)?;
        let mut env = HashMap::new();
        saved
            .connections
            .for_project(&saved.project(id).unwrap().proxy)
            .apply(Tool::Claude, &mut env)?;
        assert_eq!(env["ALL_PROXY"], raw);
        assert_eq!(env["NO_PROXY"], "localhost,127.0.0.1,::1,test.local");
        saved.strip_proxy_credentials();
        assert!(!serde_json::to_string(&saved)?.contains("\"sealed\""));
        let mut legacy = endpoint.clone();
        legacy.sealed = platform::protect(&format!("FarDock proxy v1\n{raw}"))?;
        assert_eq!(legacy.full_url()?, raw);
        legacy.url = "http://localhost:1081".into();
        assert!(legacy.full_url().is_err());
        let mut tampered = endpoint;
        tampered.url = "http://localhost:1081".into();
        assert!(tampered.full_url().is_err());
        Ok(())
    }
}
