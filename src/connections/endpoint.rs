//! 同一份草稿供全局和各 Agent 编辑。预览、探测和磁盘规则分开处理凭据。
mod probe;
#[cfg(test)]
mod tests;
mod view;

use super::{Language, Proxy, Tool, validate_proxy};
use crate::{find::Line, workspace::Workspace};
use gpui::{ClipboardItem, Context, Keystroke};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use probe::Feedback;
use std::net::Ipv6Addr;
use url::Url;
use zeroize::{Zeroize, Zeroizing};

const SCHEMES: [&str; 4] = ["http", "https", "socks5", "socks5h"];
const DEFAULT_PORTS: [u16; 4] = [80, 443, 1080, 1080];
const USERINFO: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Host,
    Port,
    User,
    Password,
    Bypass,
}

use Field::*;

const FIELDS: [Field; 5] = [Host, Port, User, Password, Bypass];

#[derive(Default)]
pub(super) struct Endpoint {
    scheme: usize,
    lines: [Line; 5],
    saved: Option<(usize, [Zeroizing<String>; 5])>,
    focus: Option<Field>,
    menu: Option<usize>,
    auth_open: bool,
    show_password: bool,
    rejected: [bool; 5],
    feedback: Feedback,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.lines[User as usize].query.zeroize();
        self.lines[Password as usize].query.zeroize();
    }
}

impl Endpoint {
    pub(super) fn from_rule(rule: &Proxy, lang: Language) -> Result<Self, &'static str> {
        let mut endpoint = Self::default();
        let url = rule.full_url(lang)?;
        if !url.is_empty() && !endpoint.import(&url) {
            return Err(lang.t("无法读取代理地址", "Cannot read proxy address"));
        }
        endpoint.lines[Bypass as usize] = Line::from_text(rule.bypass().to_owned());
        endpoint.mark_saved();
        Ok(endpoint)
    }

    fn import(&mut self, raw: &str) -> bool {
        let raw = raw.trim();
        if validate_proxy(raw, "", Language::English).is_err() {
            return false;
        }
        let Ok(url) = Url::parse(raw) else {
            return false;
        };
        let Some(scheme) = SCHEMES.iter().position(|s| *s == url.scheme()) else {
            return false;
        };
        let Some(host) = url.host_str() else {
            return false;
        };
        let Ok(user) = percent_decode_str(url.username()).decode_utf8() else {
            return false;
        };
        let Ok(pass) = percent_decode_str(url.password().unwrap_or("")).decode_utf8() else {
            return false;
        };
        self.scheme = scheme;
        self.lines[Host as usize] = Line::from_text(host.trim_matches(['[', ']']).into());
        self.lines[Port as usize] =
            Line::from_text(url.port().unwrap_or(DEFAULT_PORTS[scheme]).to_string());
        self.lines[User as usize].query.zeroize();
        self.lines[Password as usize].query.zeroize();
        self.lines[User as usize] = Line::from_text(user.into_owned());
        self.lines[Password as usize] = Line::from_text(pass.into_owned());
        self.auth_open = self.has_auth();
        self.show_password = false;
        true
    }

    fn value(&self, field: Field) -> &str {
        &self.lines[field as usize].query
    }

    fn has_auth(&self) -> bool {
        !self.value(User).is_empty() || !self.value(Password).is_empty()
    }

    pub(super) fn is_blank(&self) -> bool {
        self.lines[..Bypass as usize]
            .iter()
            .all(|line| line.query.is_empty())
            && !self.rejected.contains(&true)
    }

    pub(super) fn bypass(&self) -> &str {
        self.value(Bypass).trim()
    }

    pub(super) fn load_pending_bypass(&mut self, value: &str) {
        self.lines[Bypass as usize] = Line::from_text(value.to_owned());
        self.mark_saved();
    }

    pub(super) fn changed(&self) -> bool {
        self.rejected.contains(&true)
            || match &self.saved {
                Some((scheme, original)) => {
                    *scheme != self.scheme
                        || original
                            .iter()
                            .zip(&self.lines)
                            .any(|(old, new)| **old != new.query)
                }
                None => self.scheme != 0 || !self.is_blank() || !self.bypass().is_empty(),
            }
    }

    pub(super) fn mark_saved(&mut self) {
        self.saved = Some((
            self.scheme,
            FIELDS.map(|f| Zeroizing::new(self.value(f).to_owned())),
        ));
    }

    pub(super) fn copy_from(&mut self, source: &Self) {
        self.blur();
        self.lines[User as usize].query.zeroize();
        self.lines[Password as usize].query.zeroize();
        self.lines = FIELDS.map(|field| Line::from_text(source.value(field).into()));
        self.scheme = source.scheme;
        self.auth_open = self.has_auth();
        self.rejected = source.rejected;
        self.feedback = Feedback::Idle;
    }

    fn input_error(&self, lang: Language) -> Option<&'static str> {
        let field = FIELDS.into_iter().find(|f| self.rejected[*f as usize])?;
        Some(match field {
            Host => lang.t(
                "代理地址无效，请重新输入主机或粘贴完整代理 URL。",
                "Invalid host. Enter a host or paste a full proxy URL.",
            ),
            Port => lang.t(
                "请输入有效端口（1–65535）。",
                "Enter a port from 1 to 65535.",
            ),
            User | Password => lang.t(
                "认证信息过长或包含控制字符，请重新输入。",
                "Re-enter credentials without control characters or excessive length.",
            ),
            Bypass => lang.t(
                "请检查 NO_PROXY 内容和长度。",
                "Check NO_PROXY entries and length.",
            ),
        })
    }

    fn server(&self, lang: Language) -> Result<(String, u16), &'static str> {
        let invalid = lang.t(
            "代理地址格式无效，请检查地址和协议。",
            "Check the proxy host and protocol.",
        );
        if let Some(message) = self.input_error(lang) {
            return Err(message);
        }
        let host = self.value(Host).trim();
        if host.is_empty() {
            return Err(lang.t(
                "请输入代理服务器地址（主机名或 IP）。",
                "Enter a hostname or IP address.",
            ));
        }
        if host.contains(['/', '@', '#', '?', '\\'])
            || host.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(invalid);
        }
        let host = if host.contains(':') {
            let bare = host
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .unwrap_or(host);
            format!("[{}]", bare.parse::<Ipv6Addr>().map_err(|_| invalid)?)
        } else {
            host.to_owned()
        };
        let port = self
            .value(Port)
            .parse::<u16>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or(lang.t(
                "请输入有效端口（1–65535）。",
                "Enter a port from 1 to 65535.",
            ))?;
        Ok((host, port))
    }

    fn url(&self, lang: Language) -> Result<Zeroizing<String>, &'static str> {
        use std::fmt::Write;
        let (host, port) = self.server(lang)?;
        let user = self.value(User);
        let pass = self.value(Password);
        if user.chars().any(|c| c.is_whitespace() || c.is_control())
            || pass.chars().any(char::is_control)
        {
            return Err(lang.t(
                "请检查用户名和密码格式。",
                "Check the username and password.",
            ));
        }
        let mut url = Zeroizing::new(String::with_capacity(
            (user.len() + pass.len()) * 3 + host.len() + 32,
        ));
        url.push_str(SCHEMES[self.scheme]);
        url.push_str("://");
        if self.has_auth() {
            let _ = write!(url, "{}", utf8_percent_encode(user, USERINFO));
            if !pass.is_empty() {
                let _ = write!(url, ":{}", utf8_percent_encode(pass, USERINFO));
            }
            url.push('@');
        }
        let _ = write!(url, "{host}:{port}");
        validate_proxy(&url, self.value(Bypass), lang)?;
        Ok(url)
    }

    pub(super) fn rule(&self, lang: Language) -> Result<Proxy, &'static str> {
        Proxy::custom(&self.url(lang)?, self.value(Bypass), lang)
    }

    pub(super) fn preview(&self) -> Option<(String, bool)> {
        if self.has_auth() {
            self.url(Language::English).ok()?;
        }
        let (host, port) = self.server(Language::English).ok()?;
        let url = format!("{}://{host}:{port}", SCHEMES[self.scheme]);
        validate_proxy(&url, self.value(Bypass), Language::English).ok()?;
        Some((url, self.has_auth()))
    }

    pub(super) fn focused(&self) -> bool {
        self.focus.is_some() || self.menu.is_some()
    }

    pub(super) fn blur(&mut self) {
        self.focus = None;
        self.menu = None;
        self.show_password = false;
    }

    fn select(&mut self, field: Field) {
        self.menu = None;
        self.focus = Some(field);
        let line = &mut self.lines[field as usize];
        line.all = !line.query.is_empty();
    }

    fn choose_scheme(&mut self, scheme: usize) {
        self.menu = None;
        if self.scheme != scheme {
            self.scheme = scheme;
            self.feedback = Feedback::Idle;
        }
    }

    pub(super) fn insert(&mut self, input: &str) -> bool {
        let Some(field) = self.focus else {
            return self.menu.is_some();
        };
        self.feedback = Feedback::Idle;
        // 整串粘贴若含凭据，失败也不能让原串落入可见的地址框。
        if field == Host && (input.contains("://") || input.contains('@')) {
            if self.import(input) {
                self.rejected[..Bypass as usize].fill(false);
            } else {
                self.rejected[Host as usize] = true;
            }
            return true;
        }
        let digits;
        let input = if field == Port {
            digits = input
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>();
            digits.as_str()
        } else {
            input
        };
        let line = &mut self.lines[field as usize];
        let max = match field {
            Port => 5,
            Host => 255,
            _ => 4096,
        };
        let n = if line.all {
            0
        } else {
            line.query.chars().count()
        };
        if input.is_empty()
            || n + input.chars().count() > max
            || input.chars().any(char::is_control)
        {
            self.rejected[field as usize] = true;
            return true;
        }
        self.rejected[field as usize] = false;
        if matches!(field, User | Password) && line.all {
            line.query.zeroize();
        }
        line.insert(input, max);
        true
    }
}

impl Workspace {
    pub(super) fn endpoint_key(
        &mut self,
        target: Option<Tool>,
        key: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let name = key.key.as_str();
        if matches!(name, "delete" | "backspace") {
            self.clear_proxy_error(target);
        }
        let Some(draft) = self.endpoint_mut(target) else {
            return false;
        };
        let ctrl = key.modifiers.control;
        if let Some(index) = draft.menu {
            let len = SCHEMES.len();
            match name {
                "enter" => draft.choose_scheme(index),
                "up" => draft.menu = Some((index + len - 1) % len),
                "down" => draft.menu = Some((index + 1) % len),
                "tab" => draft.select(Host),
                "escape" => draft.blur(),
                _ => {}
            }
        } else if let Some(field) = draft.focus {
            let line = &mut draft.lines[field as usize];
            match name {
                "escape" => draft.blur(),
                "tab" => {
                    let mut i = field as usize;
                    loop {
                        i = (i + if key.modifiers.shift {
                            FIELDS.len() - 1
                        } else {
                            1
                        }) % FIELDS.len();
                        if draft.auth_open || !matches!(FIELDS[i], User | Password) {
                            break;
                        }
                    }
                    draft.select(FIELDS[i]);
                }
                "a" if ctrl => line.all = !line.query.is_empty(),
                "c" if ctrl && line.all && field != Password => {
                    cx.write_to_clipboard(ClipboardItem::new_string(line.query.clone()))
                }
                "v" if ctrl => self.paste(cx),
                "left" | "right" | "home" | "end" => line.edit(name),
                "backspace" | "delete" => {
                    draft.feedback = Feedback::Idle;
                    draft.rejected[field as usize] = false;
                    if matches!(field, User | Password) && line.all {
                        line.query.zeroize();
                        *line = Line::default();
                    } else {
                        line.edit(name);
                    }
                }
                "enter" | "s" if ctrl || name == "enter" => return false,
                _ => return ctrl,
            }
        } else {
            return false;
        }
        cx.notify();
        true
    }
}
