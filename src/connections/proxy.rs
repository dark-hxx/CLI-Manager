//! Only a credential-free endpoint and an optional DPAPI envelope may be serialized.
use super::{Connections, Language, ProjectProxy, Tool, address};
use crate::provider::platform;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use url::Url;
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;

const AUTH_HEADER: &str = "FarDock proxy v1\n";
const KEYS: [&str; 4] = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) enum Proxy {
    #[default]
    Inherit,
    Direct,
    Custom {
        url: String,
        bypass: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        auth: Vec<u8>,
    },
}

// Extract the public authority before parsing, so URL errors never contain passwords.
// URL-encoded credentials must remain byte-for-byte identical when sent to each CLI.
fn split_endpoint(raw: &str) -> Option<(String, bool)> {
    let (scheme, rest) = raw.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https" | "socks5" | "socks5h")
        || raw.len() > 4096
        || raw.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return None;
    }
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains(['/', '\\', '?', '#']) {
        return None;
    }
    let (authority, authenticated) = match rest.split_once('@') {
        Some((userinfo, host)) => {
            if userinfo.is_empty() || userinfo == ":" || !userinfo.is_ascii() {
                return None;
            }
            for (pos, _) in userinfo.match_indices('%') {
                if !userinfo
                    .as_bytes()
                    .get(pos + 1..pos + 3)?
                    .iter()
                    .all(u8::is_ascii_hexdigit)
                {
                    return None;
                }
            }
            let (user, password) = userinfo.split_once(':').unwrap_or((userinfo, ""));
            for (value, is_user) in [(user, true), (password, false)] {
                let bytes =
                    Zeroizing::new(percent_encoding::percent_decode_str(value).collect::<Vec<_>>());
                let decoded = std::str::from_utf8(&bytes).ok()?;
                if decoded
                    .chars()
                    .any(|c| c.is_control() || is_user && c.is_whitespace())
                {
                    return None;
                }
            }
            (host, true)
        }
        None => (rest, false),
    };
    if authority.is_empty() || authority.ends_with(':') || authority.contains(['%', '@']) {
        return None;
    }
    let public = format!("{scheme}://{authority}");
    let parsed = Url::parse(&public).ok()?;
    if parsed.port() == Some(0) || !address(parsed.host_str()?.trim_matches(['[', ']'])) {
        return None;
    }
    Some((public, authenticated))
}

pub(super) fn valid_bypass(value: &str) -> bool {
    value.len() <= 4096
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".:[]-_,*;/ \t\r\n".contains(&b))
}

pub(super) fn validate_proxy(url: &str, bypass: &str, lang: Language) -> Result<(), &'static str> {
    checked_endpoint(url, bypass, lang).map(|_| ())
}

fn checked_endpoint(
    url: &str,
    bypass: &str,
    lang: Language,
) -> Result<(String, bool), &'static str> {
    let endpoint = split_endpoint(url).ok_or(lang.t(
        "代理地址无效，请检查协议、主机、端口和认证信息",
        "Invalid proxy address. Check protocol, host, port and credentials.",
    ))?;
    if !valid_bypass(bypass) {
        return Err(lang.t(
            "请检查 NO_PROXY 排除项，使用逗号、分号或空格分隔",
            "Check NO_PROXY entries. Separate them with commas, semicolons or spaces.",
        ));
    }
    Ok(endpoint)
}

pub(super) fn merge_no_proxy(raw: &str) -> String {
    let mut seen = HashSet::new();
    ["localhost", "127.0.0.1", "::1"]
        .into_iter()
        .chain(raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace()))
        .filter(|e| !e.is_empty() && seen.insert(e.to_ascii_lowercase()))
        .collect::<Vec<_>>()
        .join(",")
}

impl Proxy {
    pub(super) fn custom(raw: &str, bypass: &str, lang: Language) -> Result<Self, &'static str> {
        let (url, authenticated) = checked_endpoint(raw, bypass, lang)?;
        let auth = if authenticated {
            let plain = Zeroizing::new(format!("{AUTH_HEADER}{raw}"));
            platform::protect(&plain).map_err(|_| {
                lang.t(
                    "无法在本机加密代理凭据，未保存",
                    "Cannot protect proxy credentials on this device. Not saved.",
                )
            })?
        } else {
            Vec::new()
        };
        Ok(Self::Custom {
            url,
            bypass: bypass.trim().into(),
            auth,
        })
    }

    pub(super) fn bypass(&self) -> &str {
        match self {
            Self::Custom { bypass, .. } => bypass,
            _ => "",
        }
    }

    pub(super) fn full_url(&self, lang: Language) -> Result<Zeroizing<String>, &'static str> {
        let Self::Custom { url, auth, .. } = self else {
            return Ok(Zeroizing::default());
        };
        if auth.is_empty() {
            return Ok(Zeroizing::new(url.clone()));
        }
        let error = lang.t(
            "代理凭据无法解密或地址已变更，请重新配置",
            "Proxy credentials unavailable or endpoint changed. Configure the proxy again.",
        );
        let protected = platform::unprotect(auth).map_err(|_| error)?;
        let raw = protected.strip_prefix(AUTH_HEADER).ok_or(error)?;
        // Never re-target saved credentials by changing only the readable endpoint.
        if !split_endpoint(raw).is_some_and(|(saved, has_auth)| has_auth && saved == *url) {
            return Err(error);
        }
        Ok(Zeroizing::new(raw.to_owned()))
    }

    pub(super) fn valid(&self) -> bool {
        match self {
            Self::Direct | Self::Inherit => true,
            Self::Custom { url, bypass, auth } => {
                split_endpoint(url).is_some_and(|(_, has_auth)| !has_auth)
                    && valid_bypass(bypass)
                    && auth.len() <= 16 * 1024
            }
        }
    }
}

impl Connections {
    pub(super) fn rule(&self, tool: Option<Tool>) -> &Proxy {
        match tool {
            None => &self.global,
            Some(tool) => self.cli.get(tool.proxy_id()).unwrap_or(&Proxy::Inherit),
        }
    }

    pub(super) fn global_enabled(&self) -> bool {
        !self.global_disabled && matches!(self.global, Proxy::Custom { .. })
    }

    pub(super) fn set_global(&mut self, enabled: bool, rule: Proxy) {
        self.pending_bypass.clear();
        self.global_disabled = !enabled && matches!(rule, Proxy::Custom { .. });
        self.global = rule;
    }

    pub(super) fn set_agent(&mut self, tool: Tool, rule: Proxy) {
        if matches!(rule, Proxy::Inherit) {
            self.cli.remove(tool.proxy_id());
        } else {
            self.cli.insert(tool.proxy_id().into(), rule);
        }
    }

    pub(crate) fn for_project(&self, mode: ProjectProxy) -> Self {
        let global = match mode {
            ProjectProxy::Direct => Proxy::Direct,
            ProjectProxy::System => Proxy::Inherit,
            _ if self.global_disabled => Proxy::Inherit,
            _ => self.global.clone(),
        };
        let cli = if mode == ProjectProxy::Follow {
            self.cli.clone()
        } else {
            Default::default()
        };
        Self {
            global,
            cli,
            ..Default::default()
        }
    }

    // A blank shell must not inherit the agent associated with a project's startup command.
    pub(crate) fn for_launch(&self, mode: ProjectProxy, startup: Option<&str>) -> Self {
        let mut selected = self.for_project(mode);
        if let Some(tool) = startup.and_then(startup_agent) {
            selected.global = selected.effective(tool).clone();
            selected.cli.clear();
        }
        selected
    }

    fn effective(&self, tool: Tool) -> &Proxy {
        match self.rule(Some(tool)) {
            Proxy::Inherit if self.global_disabled => &Proxy::Inherit,
            Proxy::Inherit => &self.global,
            rule => rule,
        }
    }

    pub(crate) fn apply(
        &self,
        tool: Tool,
        env: &mut HashMap<String, String>,
        lang: Language,
    ) -> Result<()> {
        if matches!(tool, Tool::Ssh | Tool::CustomShell(_)) {
            return Ok(());
        }
        let proxy = self.effective(tool);
        if matches!(proxy, Proxy::Inherit) {
            return Ok(());
        }
        ensure!(proxy.valid(), "Invalid proxy settings");
        let mut explicit = [false; 4];
        for name in env.keys() {
            if let Some(index) = KEYS.iter().position(|k| name.eq_ignore_ascii_case(k)) {
                ensure!(!explicit[index], "Duplicate project proxy variable");
                explicit[index] = true;
            }
        }
        let url = proxy.full_url(lang).map_err(anyhow::Error::msg)?;
        let bypass = if matches!(proxy, Proxy::Direct) {
            // Mask inherited values without suppressing explicit project URLs or later Shell commands.
            String::new()
        } else {
            merge_no_proxy(proxy.bypass())
        };
        for (index, key) in KEYS.into_iter().enumerate() {
            if explicit[index] {
                continue;
            }
            let value = if index == 3 {
                bypass.as_str()
            } else {
                url.as_str()
            };
            env.insert(key.into(), value.into());
            // ConPTY rejects case-insensitive duplicates (and logs their values); WSL uses WSLENV.
            if !cfg!(windows) {
                env.insert(key.to_ascii_lowercase(), value.into());
            }
        }
        Ok(())
    }
}

fn startup_agent(command: &str) -> Option<Tool> {
    // Match command positions, not arbitrary arguments (e.g. "echo codex").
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
            let name = match part.chars().next()? {
                quote @ ('\'' | '"') => part[1..].split_once(quote)?.0,
                _ => part.split_ascii_whitespace().next()?,
            };
            let file = name.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
            let cmd = [".exe", ".cmd", ".bat", ".ps1"]
                .iter()
                .find_map(|ext| file.strip_suffix(ext))
                .unwrap_or(&file);
            if matches!(cmd, "dst" | "dsh" | "deepseek-harness-tui") {
                return Some(Tool::DeepSeek);
            }
            Tool::CLIS
                .into_iter()
                .find(|tool| tool.command() == cmd || tool.proxy_id() == cmd)
        })
}
