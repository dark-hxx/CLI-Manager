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
    selected: Option<Ipv4Addr>,
    pub(crate) review: Option<(LocalCore, Option<Ipv4Addr>, View)>,
    use_https: bool,
    english: bool,
}

struct Local {
    core: LocalCore,
    adapters: Vec<(Ipv4Addr, String)>,
    active: Option<String>,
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
    Ok(Some(describe(core, &c.info()?)))
}

fn describe(core: LocalCore, info: &Value) -> Local {
    let adapters = ordered_adapters(interfaces(), core.lan, info);
    let active = core
        .lan
        .and_then(|ip| verified_endpoint(&core.base, ip, &adapters, info));
    Local {
        core,
        adapters,
        active,
    }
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
    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }

    pub fn overview(
        &mut self,
        c: &Client,
        info: &Value,
        core: Option<LocalCore>,
        english: bool,
        rows: bool,
    ) -> Result<View> {
        self.english = english;
        let local = core.map(|v| describe(v, info));
        let mut panel = self.settings(c, local.as_ref())?;
        let direct = local.as_ref().and_then(|v| v.active.as_ref());
        let remote = https(c);
        if self.review.is_none() && (direct.is_some() || remote.is_some()) {
            if !self.editing {
                panel.1.controls.clear();
                panel
                    .0
                    .actions
                    .retain(|a| matches!(a.id.as_str(), "lan.direct" | "lan.https"));
                let mut lines = Vec::new();
                if let Some(url) = direct {
                    let name = local
                        .as_ref()
                        .and_then(|v| v.adapters.iter().find(|(ip, _)| Some(*ip) == v.core.lan))
                        .map(|(_, name)| name.as_str())
                        .unwrap_or("LAN");
                    if rows {
                        panel.info(self.t("网络接口", "Adapter"), crate::clean(name, 75), false);
                        panel.info(self.t("手机访问地址", "Phone URL"), url.clone(), true);
                    } else {
                        lines.push(format!("{} · {url}", crate::clean(name, 75)));
                    }
                }
                if let Some(url) = remote {
                    if rows && url.len() <= 256 {
                        panel.info("HTTPS", url, true);
                    } else {
                        lines.push(crate::clean(&url, 140));
                    }
                }
                panel.0.body = lines.join("\n");
            }
            panel = panel.action(
                "board.network",
                if self.editing {
                    self.t("收起网络设置", "Close network settings")
                } else {
                    self.t("修改网络", "Edit network")
                },
            );
        }
        Ok(panel)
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
        if id.starts_with("lan.") || id == "mobile" {
            self.review = None;
        }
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
            "lan.forget" => {
                ensure!(
                    devices.address().is_none(),
                    self.t("请先完成或取消当前配对", "Finish or cancel pairing first")
                );
                c.mobile = None;
                c.save()?;
                self.use_https = false;
                self.settings(c, local_network(c)?.as_ref())
            }
            "lan.access" | "lan.refresh" => {
                if id == "lan.access" {
                    self.selected = None;
                }
                self.settings(c, local_network(c)?.as_ref())
            }
            "lan.adapter" | "lan.enable" | "lan.disable" => {
                let local = local_network(c)?.context(self.t(
                    "本机内核不可用，请重新检测",
                    "Local Core unavailable; check again",
                ))?;
                if id == "lan.adapter" {
                    let ip = text
                        .context(self.t("请选择网卡", "Select an adapter"))?
                        .parse::<Ipv4Addr>()?;
                    ensure!(
                        local.adapters.iter().any(|(found, _)| *found == ip),
                        self.t(
                            "网卡已变化，请重新选择",
                            "Adapter changed. Select it again."
                        )
                    );
                    self.selected = Some(ip);
                    if local.core.lan.is_none() || local.core.lan == Some(ip) {
                        return self.settings(c, Some(&local));
                    }
                } else {
                    ensure!(
                        (id == "lan.enable") == local.core.lan.is_none(),
                        self.t("监听状态已改变，请刷新", "Listener changed. Refresh first.")
                    );
                }
                let target = if id == "lan.disable" {
                    None
                } else {
                    let ip = self
                        .selected
                        .context(self.t("请选择网卡", "Select an adapter"))?;
                    ensure!(
                        local.adapters.iter().any(|(found, _)| *found == ip),
                        self.t(
                            "网卡已变化，请重新选择",
                            "Adapter changed. Select it again."
                        )
                    );
                    Some(ip)
                };
                ensure!(
                    devices.address().is_none(),
                    self.t(
                        "请先完成或取消当前配对，再更改监听地址。",
                        "Finish or cancel pairing before changing the listener."
                    )
                );
                self.confirm(c, local.core, target)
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

    fn settings(&mut self, c: &Client, local: Option<&Local>) -> Result<View> {
        let title = self.t("网络连接", "Network");
        let mut view = if let Some(local) = local {
            let active = local.core.lan;
            let proposed = self.review.as_ref().and_then(|(_, target, _)| *target);
            if proposed.is_some_and(|ip| !local.adapters.iter().any(|(address, _)| ip == *address))
            {
                self.review = None;
            }
            let selected = self
                .review
                .as_ref()
                .and_then(|(_, target, _)| *target)
                .or(active)
                .or(self.selected)
                .filter(|ip| local.adapters.iter().any(|(addr, _)| addr == ip))
                .or_else(|| local.adapters.first().map(|(ip, _)| *ip));
            self.selected = selected;
            let mut hint = if let Some(url) = &local.active {
                format!(
                    "{}\n{}",
                    url,
                    self.t(
                        "已开启指定网卡访问，仅限可信网络。",
                        "Enabled on a single interface. Use trusted networks only."
                    )
                )
            } else if active.is_some() {
                self.t(
                    "监听地址与可用网卡不匹配，请切换网卡或恢复仅本机访问。",
                    "Listener mismatch. Switch adapters or return to local-only access.",
                )
                .into()
            } else if selected.is_some() {
                self.t(
                    "仅本机访问。选择手机可达的网卡，开启访问后扫码。使用 NetBird 等虚拟网络时，手机也需接入。",
                    "Local only. Choose a reachable adapter and enable access to pair. For NetBird or similar, connect the phone to the same network.",
                ).into()
            } else {
                self.t(
                    "未找到可用的私网网卡。请检查网络后刷新。",
                    "No private adapter was found. Check your network and refresh.",
                )
                .into()
            };
            if self.review.is_some() {
                hint.push_str(self.t(
                    "\n待确认，当前监听地址尚未改变。",
                    "\nAwaiting confirmation. The listener has not changed.",
                ));
            }
            let mut v = View::new(title, hint)
                .action("lan.refresh", self.t("刷新网卡", "Refresh adapters"));
            if active.is_some() || selected.is_some() {
                v = v.section(self.t("本机内核", "Local Core")).toggle(
                    if active.is_some() {
                        "lan.disable"
                    } else {
                        "lan.enable"
                    },
                    self.t("允许局域网访问", "Allow LAN access"),
                    active.is_some(),
                );
            }
            if let Some(selected) = selected {
                let options = local
                    .adapters
                    .iter()
                    .map(|(ip, name)| (ip.to_string(), format!("{name}  ·  {ip}")))
                    .collect();
                v = v.choice(
                    "lan.adapter",
                    self.t("网络接口", "Network adapter"),
                    &selected.to_string(),
                    options,
                );
            }
            if local.active.is_some() && self.review.is_none() {
                v = v.action("lan.direct", self.t("扫码配对", "Pair over LAN"));
            }
            v
        } else {
            View::new(title,self.t("当前内核不支持从此处更改监听。手机端请使用指向同一内核的 HTTPS 地址。","This Core cannot be configured here. Use an HTTPS address that reaches the same Core."))
        };
        view = view.section(self.t("跨网络连接", "Remote access")).input(
            "mobile",
            self.t(
                "手机 HTTPS 地址 · 保存并配对",
                "Phone HTTPS URL · Save and pair",
            ),
            "https://",
        );
        if let Some(remote) = https(c) {
            view.0
                .body
                .push_str(&format!("\nHTTPS · {}", crate::clean(&remote, 140)));
            view = view.action("lan.https", self.t("HTTPS 配对", "Pair via HTTPS"));
            if c.mobile.is_some() {
                view = view.confirm(
                    "lan.forget",
                    self.t("清除自定义 HTTPS 地址", "Forget custom HTTPS URL"),
                );
            }
        }
        Ok(view
            .action("lan.access", self.t("刷新网络状态", "Refresh network"))
            .action(
                "device.list",
                self.t("管理已授权设备", "Authorized devices"),
            ))
    }

    fn confirm(&mut self, c: &Client, core: LocalCore, target: Option<Ipv4Addr>) -> Result<View> {
        let live = check_impact(&c.get("/sessions")?)?;
        let port = Url::parse(&core.base)?
            .port_or_known_default()
            .context("本机端口无效")?;
        let next = SocketAddrV4::new(target.unwrap_or(Ipv4Addr::LOCALHOST), port);
        let warning = if target.is_some() {
            self.t("仅在可信网络开启。HTTP 明文可能泄露凭据、终端与文件内容。设置会保留；离开前请关闭。若防火墙询问，仅允许专用网络。","Use trusted networks only. HTTP exposes credentials, terminal and file contents. This setting persists. Allow private networks only, then disable before leaving.")
        } else {
            self.t(
                "局域网连接将断开，已授权设备不会自动撤销。",
                "LAN access will stop. Devices remain authorized.",
            )
        };
        let body = if self.english {
            format!(
                "Listen: {next}\nCore will restart. {live} running sessions may disconnect.\n{warning}"
            )
        } else {
            format!("目标：{next}\n将重启内核，{live} 个运行中会话可能暂时断开。\n{warning}")
        };
        let view = View::new(self.t("确认监听变更", "Review access change"), body)
            .confirm(
                "component.listen",
                format!(
                    "{} {next}",
                    self.t("重启内核并监听", "Restart Core and listen on")
                ),
            )
            .action("lan.access", self.t("取消", "Cancel"));
        self.review = Some((core, target, view.clone()));
        Ok(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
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
