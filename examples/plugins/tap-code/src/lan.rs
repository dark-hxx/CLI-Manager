//! Only the authenticated desktop connection talks to Core; the phone origin
//! is a QR payload, not a destination for desktop credentials.
#[cfg(windows)]
mod adapters;

use crate::{
    Client, View,
    devices::{self, Devices},
    local::{self, LocalCore},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::net::{Ipv4Addr, SocketAddrV4};
use url::Url;

#[cfg(windows)]
pub use adapters::interfaces;
#[cfg(not(windows))]
pub fn interfaces() -> Vec<(Ipv4Addr, String)> {
    Vec::new()
}

fn shared_range(ip: Ipv4Addr) -> bool {
    matches!(ip.octets(), [100, 64..=127, _, _])
}

#[derive(Default)]
pub struct Network {
    pub(crate) editing: bool,
    current: Option<Local>,
    use_https: bool,
    english: bool,
}

struct Local {
    core: LocalCore,
    adapters: Vec<(Ipv4Addr, String)>,
    active: Option<String>,
    target: Ipv4Addr,
}

impl Local {
    fn unavailable(&self) -> bool {
        self.core.lan.is_some() && self.active.is_none()
    }

    fn accepts(&self, ip: Ipv4Addr) -> bool {
        ip == Ipv4Addr::LOCALHOST || self.adapters.iter().any(|(v, _)| *v == ip)
    }

    fn changing(&self) -> bool {
        self.target != self.core.lan.unwrap_or(Ipv4Addr::LOCALHOST)
    }
}

fn verified_endpoint(
    base: &str,
    ip: Ipv4Addr,
    adapters: &[(Ipv4Addr, String)],
    info: &Value,
) -> Option<String> {
    if !(ip.is_private() || shared_range(ip)) || !adapters.iter().any(|(actual, _)| *actual == ip) {
        return None;
    }
    let addr = base.strip_prefix("http://")?.parse::<SocketAddrV4>().ok()?;
    if *addr.ip() != Ipv4Addr::LOCALHOST || addr.port() == 0 {
        return None;
    }
    let listen = info["listenAddress"]
        .as_str()?
        .parse::<SocketAddrV4>()
        .ok()?;
    if listen != SocketAddrV4::new(ip, addr.port()) {
        return None;
    }
    Some(format!("http://{listen}"))
}

fn local_network(c: &Client) -> Result<Option<Local>> {
    let Some(core) = local::discover().filter(|core| core.base == c.base && core.can_manage())
    else {
        return Ok(None);
    };
    Ok(Some(describe(core, &c.info()?, interfaces(), None)))
}

fn describe(
    core: LocalCore,
    info: &Value,
    interfaces: Vec<(Ipv4Addr, String)>,
    prior: Option<&Local>,
) -> Local {
    let mut adapters = ordered_adapters(interfaces, core.lan, info);
    let active = core
        .lan
        .and_then(|ip| verified_endpoint(&core.base, ip, &adapters, info));
    if active.is_none() {
        adapters.retain(|(ip, _)| Some(*ip) != core.lan);
    }
    adapters.truncate(23);
    let target = core
        .lan
        .filter(|_| active.is_some())
        .unwrap_or(Ipv4Addr::LOCALHOST);
    let mut next = Local {
        core,
        adapters,
        active,
        target,
    };
    if let Some(old) = prior
        && old.core == next.core
        && old.active == next.active
        && next.accepts(old.target)
    {
        next.target = old.target;
    }
    next
}

pub(crate) fn ordered_adapters(
    mut adapters: Vec<(Ipv4Addr, String)>,
    active: Option<Ipv4Addr>,
    info: &Value,
) -> Vec<(Ipv4Addr, String)> {
    let reported = info["lanAddresses"].as_array();
    adapters.sort_by_key(|(ip, _)| {
        let addr = ip.to_string();
        (
            Some(*ip) != active,
            shared_range(*ip),
            !reported.is_some_and(|rows| rows.iter().any(|row| row == &addr)),
            *ip,
        )
    });
    // The host choice control accepts 24 options. Keep the active/default IP
    // first but don't let a large set of VM adapters hide a VPN interface.
    if let Some((_, rest)) = adapters.split_first_mut() {
        rest.sort_by_key(|(ip, name)| {
            !(shared_range(*ip)
                || ["netbird", "tailscale", "wireguard"]
                    .iter()
                    .any(|brand| name.to_ascii_lowercase().contains(brand)))
        });
    }
    adapters.truncate(24);
    adapters
}

fn https(c: &Client) -> Option<String> {
    devices::mobile_address(c.mobile.as_deref().unwrap_or(&c.base)).ok()
}

// Both the dashboard and the final service check must treat unknown states as unsafe.
pub(crate) fn restart_impact(rows: &Value) -> Result<(usize, usize)> {
    let mut running = 0;
    let mut at_risk = 0;
    for session in rows.as_array().context("内核未返回会话状态")? {
        match session["status"].as_str() {
            Some("exited" | "interrupted") => continue,
            Some("running") => {
                running += 1;
                // Core 656 omits restartEnds when false.
                match session.get("restartEnds") {
                    Some(Value::Bool(true)) => at_risk += 1,
                    Some(Value::Bool(false)) => {}
                    None if crate::core::key(&session["id"]).is_ok() => {}
                    _ => bail!("无法核对重启影响 / Unknown restart impact"),
                }
            }
            _ => bail!("无法核对会话状态 / Unknown session state"),
        }
    }
    Ok((running, at_risk))
}

pub(crate) fn check_impact(rows: &Value) -> Result<usize> {
    let (running, at_risk) = restart_impact(rows)?;
    ensure!(
        at_risk == 0,
        "为避免中止会话，未停止内核。请查看「内核管理」中的重启影响。/ Operation blocked to protect active sessions."
    );
    Ok(running)
}

impl Network {
    pub fn forget_https(&mut self) {
        self.use_https = false;
        self.editing = false;
    }

    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }

    pub fn refresh(&mut self, core: Option<LocalCore>, info: &Value, english: bool) {
        self.english = english;
        self.current = core.map(|core| describe(core, info, interfaces(), self.current.as_ref()));
    }

    pub fn unavailable(&self) -> bool {
        self.current.as_ref().is_some_and(Local::unavailable)
    }

    pub fn direct(&self) -> Option<&str> {
        self.current.as_ref()?.active.as_deref()
    }

    #[cfg(windows)]
    pub fn changing(&self) -> bool {
        self.current.as_ref().is_some_and(Local::changing)
    }

    pub fn select(&mut self, value: &str) -> Result<()> {
        let ip = value.parse()?;
        let local = self
            .current
            .as_mut()
            .context("请刷新网卡 / Refresh adapters")?;
        ensure!(
            local.accepts(ip),
            "网卡已变化，请刷新 / Adapter changed. Refresh first."
        );
        local.target = ip;
        Ok(())
    }

    #[cfg(windows)]
    pub fn ticket(&self, c: &Client) -> Result<local::Ticket> {
        let old = self
            .current
            .as_ref()
            .context("请重新选择网卡 / Select adapter again")?;
        let now = local_network(c)?.context("请重新检测 / Check again")?;
        ensure!(
            old.changing()
                && now.core == old.core
                && now.active == old.active
                && now.accepts(old.target),
            "监听或网卡已变化，请刷新后确认 / Listener or adapter changed. Review again."
        );
        check_impact(&c.get("/sessions")?)?;
        let ip = (old.target != Ipv4Addr::LOCALHOST).then_some(old.target);
        local::Ticket::online(now.core, Some(ip))
    }

    pub fn controls(
        &self,
        mut card: View,
        sessions: Option<&Value>,
        pairing: bool,
    ) -> Result<View> {
        let Some(local) = &self.current else {
            return Ok(card);
        };
        if local.unavailable() {
            card.0.body.push_str(self.t(
                "\n原监听网卡已失效。请选其他网卡或仅本机，也可恢复原网络后刷新。",
                "\nPrevious adapter unavailable. Select another or local only, or reconnect and refresh.",
            ));
        }
        if pairing {
            return Ok(card);
        }
        card = listener_choice(
            card,
            "lan.adapter",
            local.target,
            &local.adapters,
            self.english,
        )
        .action("lan.refresh", self.t("刷新网卡", "Refresh adapters"));
        if !local.changing() {
            return Ok(card);
        }
        let port = Url::parse(&local.core.base)?
            .port_or_known_default()
            .context("Invalid local port")?;
        let next = SocketAddrV4::new(local.target, port);
        let warning = if local.target == Ipv4Addr::LOCALHOST {
            self.t(
                "将关闭局域网访问，保留设备授权。",
                "LAN access will stop. Devices stay authorized.",
            )
        } else {
            self.t("仅限可信网络。HTTP 明文可能泄露凭据和会话内容，设置会保留。", "Trusted networks only. HTTP exposes credentials and sessions. This setting persists.")
        };
        card.0.body.push_str(&format!(
            "\n{} {next} · {warning}",
            self.t("待切换至", "Pending:")
        ));
        let Some(live) = sessions.and_then(|rows| check_impact(rows).ok()) else {
            card.0.body.push_str(self.t(
                "\n为保护会话，暂不能切换。",
                "\nChange blocked to protect sessions.",
            ));
            return Ok(card);
        };
        if self.english {
            card.0.body.push_str(&format!(
                "\nConfirmation restarts Core. {live} active sessions may disconnect."
            ));
        } else {
            card.0.body.push_str(&format!(
                "\n确认后将重启内核，{live} 个活跃会话可能暂时断开。"
            ));
        }
        let label = if local.unavailable() {
            self.t("启动", "Start")
        } else {
            self.t("切换并重启", "Switch and restart")
        };
        Ok(card.confirm("component.listen", label))
    }

    pub fn overview(&self, c: &Client, rows: bool) -> View {
        let mut view = View::new(self.t("网络连接", "Network"), "");
        let direct = self.direct();
        if let Some(url) = direct {
            if rows {
                view.info(self.t("手机访问地址", "Phone URL"), url, true);
            } else {
                view.0.body = url.to_owned();
            }
            view = view.action("lan.direct", self.t("扫码配对", "Pair over LAN"));
        } else if self.unavailable() {
            view.0.body = self
                .t(
                    "原地址已失效。请在内核管理中选择可用网卡并启动。",
                    "Old address unavailable. Choose an adapter in Core management and start.",
                )
                .into();
        } else if self.current.is_some() {
            view.0.body = self
                .t(
                    "仅本机访问。手机直连请在内核管理中选择可信网卡。",
                    "Local only. Select a trusted adapter in Core management for LAN access.",
                )
                .into();
        }
        let remote = https(c);
        if let Some(url) = &remote {
            if rows && url.len() <= 256 {
                view.info("HTTPS", url.clone(), true);
            } else {
                view.0
                    .body
                    .push_str(&format!("\nHTTPS · {}", crate::clean(url, 140)));
            }
            view = view.action("lan.https", self.t("HTTPS 配对", "Pair via HTTPS"));
        }
        if self.editing || (direct.is_none() && remote.is_none()) {
            view = view.input(
                "mobile",
                self.t(
                    "手机 HTTPS 地址 · 保存并配对",
                    "Phone HTTPS URL · Save and pair",
                ),
                "https://",
            );
            if c.mobile.is_some() {
                view = view.confirm(
                    "lan.forget",
                    self.t("清除自定义 HTTPS 地址", "Forget custom HTTPS URL"),
                );
            }
        }
        if direct.is_some() || remote.is_some() {
            view = view.action(
                "board.network",
                if self.editing {
                    self.t("收起 HTTPS 设置", "Hide HTTPS settings")
                } else {
                    self.t("HTTPS 设置", "HTTPS settings")
                },
            );
        }
        view
    }

    pub fn show(
        &mut self,
        c: &mut Client,
        devices: &mut Devices,
        english: bool,
        id: &str,
        text: Option<String>,
    ) -> Result<View> {
        self.english = english;
        match id {
            "phone" | "device.pair" => self.open(c, devices, self.use_https),
            "mobile" => {
                let addr = devices::mobile_address(
                    text.as_deref()
                        .context(self.t(
                            "请填写手机可访问的 HTTPS 地址",
                            "Enter the HTTPS URL accessible to your phone",
                        ))?
                        .trim(),
                )?;
                devices.ensure_destination(&addr)?;
                c.mobile = Some(addr.clone());
                c.save()?;
                self.use_https = true;
                devices::command(c, "device.pair", devices, Some(addr), english)
            }
            "lan.https" | "lan.direct" => {
                let use_https = id == "lan.https";
                let view = self.open(c, devices, use_https)?;
                self.use_https = use_https;
                Ok(view)
            }
            _ if id.starts_with("device.") => {
                if !id.starts_with("device.revoke.")
                    && !id.starts_with("device.forget.")
                    && let Some(uri) = devices.address()
                {
                    let still_active = if uri.starts_with("http://") {
                        local_network(c)?.and_then(|v| v.active).as_deref() == Some(uri)
                    } else {
                        https(c).as_deref() == Some(uri)
                    };
                    if !still_active {
                        return Ok(devices.disconnected(english));
                    }
                }
                devices::command(c, id, devices, None, english)
            }
            _ => bail!("{}", self.t("请重新打开手机配对", "Reopen phone pairing")),
        }
    }

    fn open(&self, c: &Client, devices: &mut Devices, use_https: bool) -> Result<View> {
        // Never switch from HTTPS to clear-text LAN if an endpoint
        // disappeared between rendering the button and acting on it.
        let uri = if use_https {
            https(c).context(self.t(
                "HTTPS 地址已失效，请重新填写。",
                "HTTPS URL unavailable. Enter it again.",
            ))?
        } else {
            local_network(c)?.and_then(|v| v.active).context(self.t(
                "局域网地址已变化，请刷新后重新选择网卡。",
                "LAN address changed. Refresh and choose your adapter again.",
            ))?
        };
        devices::command(c, "device.pair", devices, Some(uri), self.english)
    }
}

pub(super) fn listener_choice(
    card: View,
    id: &str,
    target: Ipv4Addr,
    adapters: &[(Ipv4Addr, String)],
    english: bool,
) -> View {
    let mut options = vec![(
        Ipv4Addr::LOCALHOST.to_string(),
        if english {
            "Local only · 127.0.0.1"
        } else {
            "仅本机 · 127.0.0.1"
        }
        .into(),
    )];
    options.extend(
        adapters
            .iter()
            .map(|(ip, name)| (ip.to_string(), format!("{name} · {ip}"))),
    );
    card.choice(
        id,
        if english { "Listen on" } else { "监听网卡" },
        &target.to_string(),
        options,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(windows)]
    #[test]
    fn running_tunnel_loss_recovery_and_intentional_switch_are_distinct() -> Result<()> {
        let vpn = (Ipv4Addr::new(100, 80, 1, 7), "NetBird".to_string());
        let wifi = (Ipv4Addr::new(192, 168, 1, 2), "WLAN".to_string());
        let core = LocalCore::fixture(Some(vpn.0));
        let info = json!({"listenAddress":"100.80.1.7:17642"});
        let c: Client = serde_json::from_value(
            json!({"base":core.base,"backend":"fixture","token":"fixture","bindings":{}}),
        )?;
        let mut net = Network::default();
        let refresh = |net: &mut Network, adapters| {
            net.current = Some(describe(
                core.clone(),
                &info,
                adapters,
                net.current.as_ref(),
            ));
        };
        let card = |net: &Network| net.controls(View::new("", ""), Some(&json!([])), false);
        let has = |v: View, id: &str| v.0.actions.iter().any(|a| a.id == id);
        refresh(&mut net, vec![wifi.clone()]);
        assert!(net.unavailable() && net.changing());
        assert!(!has(net.overview(&c, true), "lan.direct"));
        assert!(card(&net)?.0.body.contains("127.0.0.1:17642"));
        assert!(net.select("100.80.1.7").is_err());
        net.select("192.168.1.2")?;
        refresh(&mut net, vec![wifi.clone()]);
        let v = card(&net)?;
        assert!(v.0.body.contains("192.168.1.2:17642") && v.0.body.contains("HTTP"));
        assert!(
            v.0.actions
                .iter()
                .any(|a| a.id == "component.listen" && a.confirm && a.label == "启动")
        );
        for rows in [None, Some(json!([{"status":"running","restartEnds":true}]))] {
            assert!(!has(
                net.controls(View::new("", ""), rows.as_ref(), false)?,
                "component.listen"
            ));
        }
        let locked = net.controls(View::new("", ""), Some(&json!([])), true)?;
        assert!(locked.1.controls.is_empty() && !has(locked, "component.listen"));
        refresh(&mut net, vec![wifi.clone(), vpn.clone()]);
        assert!(!net.unavailable() && !net.changing());
        assert!(has(net.overview(&c, true), "lan.direct"));
        net.select("192.168.1.2")?;
        assert!(
            card(&net)?
                .0
                .actions
                .iter()
                .any(|a| a.label == "切换并重启" && a.confirm)
        );
        assert_eq!(net.direct(), Some("http://100.80.1.7:17642"));
        refresh(&mut net, vec![vpn]);
        assert!(!net.changing());
        net.current = Some(describe(
            LocalCore::fixture(None),
            &json!({}),
            vec![wifi],
            None,
        ));
        assert!(!net.unavailable() && !net.changing());
        net.select("192.168.1.2")?;
        assert!(net.changing() && !net.unavailable());
        Ok(())
    }

    #[test]
    fn verified_core_omits_false_for_holder_sessions() {
        assert!(check_impact(&json!([{"id":"live","status":"running"}])).is_ok());
        assert!(check_impact(&json!([{"status":"running"}])).is_err());
    }

    #[test]
    fn qr_target_requires_matching_loopback_twin_interface_and_listener() {
        let base = "http://127.0.0.1:17642";
        let ip = Ipv4Addr::new(192, 168, 1, 20);
        let adapters = [(ip, "Wi-Fi".into())];
        let info = json!({"listenAddress":"192.168.1.20:17642"});
        assert_eq!(
            verified_endpoint(base, ip, &adapters, &info).as_deref(),
            Some("http://192.168.1.20:17642")
        );
        for listen in [
            "0.0.0.0:17642",
            "192.168.1.20:17643",
            "192.168.1.21:17642",
            "127.0.0.1:17642",
        ] {
            assert!(
                verified_endpoint(base, ip, &adapters, &json!({"listenAddress":listen})).is_none()
            );
        }
        assert!(verified_endpoint(base, ip, &[], &info).is_none());
        assert!(verified_endpoint("http://192.168.1.20:17642", ip, &adapters, &info).is_none());
        let public = Ipv4Addr::new(8, 8, 8, 8);
        assert!(
            verified_endpoint(
                base,
                public,
                &[(public, String::new())],
                &json!({"listenAddress":"8.8.8.8:17642"})
            )
            .is_none()
        );
    }

    #[test]
    fn adapters_keep_active_and_overlay_destinations_visible() {
        let mut items: Vec<_> = (1..=30)
            .map(|i| (Ipv4Addr::new(192, 168, 1, i), format!("vm{i}")))
            .collect();
        let overlay = Ipv4Addr::new(100, 90, 1, 9);
        let active = Ipv4Addr::new(192, 168, 1, 29);
        items.push((overlay, "NetBird".into()));
        let sorted = ordered_adapters(items, Some(active), &json!({}));
        assert_eq!(sorted.len(), 24);
        assert_eq!(sorted[0].0, active);
        assert_eq!(sorted[1].0, overlay);
    }

    #[test]
    fn shared_range_is_bounded() {
        for (octet, valid) in [(63, false), (64, true), (127, true), (128, false)] {
            assert_eq!(shared_range(Ipv4Addr::new(100, octet, 0, 0)), valid);
        }
    }
}
