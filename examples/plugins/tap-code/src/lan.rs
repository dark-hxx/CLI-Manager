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
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
    time::Instant,
};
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Step {
    Check,
    Restart,
    Verify,
    Recover,
    Pair,
}

struct Change {
    address: SocketAddrV4,
    start: Instant,
    step: Step,
    updates: Receiver<Step>,
    worker: JoinHandle<Result<Devices>>,
}

#[derive(Default)]
pub struct Network {
    selected: Option<Ipv4Addr>,
    review: Option<(LocalCore, Option<Ipv4Addr>)>,
    work: Option<Change>,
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
    let Some(core) = local::discover().filter(|core| core.base == c.base && core.can_authorize())
    else {
        return Ok(None);
    };
    let info = c.info()?;
    let mut adapters = interfaces();
    let reported = info["lanAddresses"].as_array();
    adapters.sort_by_key(|(ip, _)| {
        let addr = ip.to_string();
        (
            Some(*ip) != core.lan,
            shared_range(*ip),
            !reported.is_some_and(|rows| rows.iter().any(|row| row == &addr)),
        )
    });
    adapters.truncate(24);
    let active = core
        .lan
        .and_then(|ip| verified_endpoint(&c.base, ip, &adapters, &info));
    Ok(Some(Local {
        core,
        adapters,
        active,
    }))
}

fn https(c: &Client) -> Option<String> {
    devices::mobile_address(c.mobile.as_deref().unwrap_or(&c.base)).ok()
}

pub(crate) fn check_impact(rows: &Value) -> Result<usize> {
    let mut running = 0;
    for session in rows.as_array().context("内核未返回会话状态")? {
        if session["status"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("无法核对会话状态")?
            == "running"
        {
            ensure!(
                session["restartEnds"] == false,
                "更改监听需要重启内核，可能中止正在运行的会话。请先在「连接详情」检查重启影响并结束有风险的会话。"
            );
            running += 1;
        }
    }
    Ok(running)
}

impl Network {
    pub fn busy(&self) -> bool {
        self.work.is_some()
    }

    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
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
        if let Some(work) = &mut self.work {
            for step in work.updates.try_iter() {
                work.step = step;
            }
            if !work.worker.is_finished() {
                return Ok(progress(
                    work.step,
                    work.address,
                    work.start.elapsed().as_secs(),
                    english,
                ));
            }
            let result = self.work.take().context("任务已结束")?.worker.join();
            *devices = Devices::default();
            match result.unwrap_or_else(|_| Err(anyhow::anyhow!("监听更改中断，请检查内核状态")))
            {
                Ok(new) => *devices = new,
                Err(err) => {
                    return Ok(View::new(
                        self.t("网络设置未完成", "Network change incomplete"),
                        crate::clean(&err.to_string(), 490),
                    )
                    .action("lan.access", self.t("返回网络设置", "Network settings")));
                }
            }
            self.use_https = false;
            if let Some(poll) = devices.poll_id() {
                return self.show(c, devices, english, &poll, None);
            }
            return self.settings(c, local_network(c)?);
        }
        if id != "lan.apply" {
            self.review = None;
        }
        match id {
            "phone" | "device.pair" => self.open(c, devices),
            "mobile" => {
                let addr = devices::mobile_address(
                    text.as_deref().context("请填写手机可访问的 HTTPS 地址")?,
                )?;
                c.mobile = Some(addr.clone());
                c.save()?;
                self.use_https = true;
                devices::command(c, "device.pair", devices, Some(addr), english)
            }
            "lan.apply" => {
                let (core, target) = self.review.take().context("确认已失效，请重新选择网卡")?;
                ensure!(c.base == core.base, "内核已切换，请重新选择");
                let address = SocketAddrV4::new(
                    target.unwrap_or(Ipv4Addr::LOCALHOST),
                    Url::parse(&c.base)?
                        .port_or_known_default()
                        .context("内核端口无效")?,
                );
                let (tx, updates) = mpsc::channel();
                let start = Instant::now();
                let client = c.clone();
                let work = thread::Builder::new()
                    .name("configure-listener".into())
                    .spawn(move || {
                        let report = |step| {
                            let _ = tx.send(step);
                        };
                        core.configure(&client, target, &report)?;
                        // Opening a pairing is part of the confirmed enable request.
                        // Timer callbacks only read status, never create new grants.
                        let mut devices = Devices::default();
                        if target.is_some() {
                            report(Step::Pair);
                            let endpoint = local_network(&client)?
                                .and_then(|status| status.active)
                                .context("监听已更改，请检查当前网卡地址")?;
                            devices::command(
                                &client,
                                "device.pair",
                                &mut devices,
                                Some(endpoint),
                                english,
                            )
                            .context("监听已更改，生成配对码失败，请重新进入手机配对")?;
                        }
                        Ok(devices)
                    })
                    .context("无法启动网络设置任务")?;
                self.work = Some(Change {
                    worker: work,
                    step: Step::Check,
                    address,
                    start,
                    updates,
                });
                Ok(progress(Step::Check, address, 0, english))
            }
            "lan.https" | "lan.direct" => {
                self.use_https = id == "lan.https";
                self.open(c, devices)
            }
            "lan.forget" => {
                c.mobile = None;
                c.save()?;
                self.use_https = false;
                self.settings(c, local_network(c)?)
            }
            "lan.access" => self.settings(c, local_network(c)?),
            "lan.adapter" | "lan.enable" | "lan.disable" => {
                let local = local_network(c)?.context("本机内核不可用，请重新检测")?;
                if id == "lan.adapter" {
                    let ip = text.context("请选择网卡")?.parse::<Ipv4Addr>()?;
                    ensure!(
                        local.adapters.iter().any(|(found, _)| *found == ip),
                        "网卡已变化，请重新选择"
                    );
                    self.selected = Some(ip);
                    if local.core.lan.is_none() || local.core.lan == Some(ip) {
                        return self.settings(c, Some(local));
                    }
                } else {
                    ensure!(
                        (id == "lan.enable") == local.core.lan.is_none(),
                        "监听状态已改变，请刷新"
                    );
                }
                let target = if id == "lan.disable" {
                    None
                } else {
                    let ip = self.selected.context("请选择网卡")?;
                    ensure!(
                        local.adapters.iter().any(|(found, _)| *found == ip),
                        "网卡已变化，请重新选择"
                    );
                    Some(ip)
                };
                self.confirm(c, local.core, target)
            }
            _ if id.starts_with("device.") => {
                if (id.starts_with("device.poll.") || id.starts_with("device.refresh."))
                    && let Some(uri) = devices.address().filter(|url| url.starts_with("http://"))
                {
                    let still_active = local::discover().is_some_and(|core| {
                        core.base == c.base
                            && core.lan.is_some_and(|ip| {
                                Url::parse(&core.base)
                                    .ok()
                                    .and_then(|u| u.port_or_known_default())
                                    .is_some_and(|port| format!("http://{ip}:{port}") == uri)
                                    && interfaces().iter().any(|(actual, _)| ip == *actual)
                            })
                    });
                    ensure!(still_active, "局域网地址已变化，请重新选择连接方式");
                }
                devices::command(c, id, devices, None, english)
            }
            _ => bail!("请重新打开手机配对"),
        }
    }

    fn open(&mut self, c: &Client, devices: &mut Devices) -> Result<View> {
        let local = local_network(c)?;
        let lan = local.as_ref().and_then(|l| l.active.clone());
        let remote = https(c);
        let endpoint = if self.use_https {
            remote.or(lan)
        } else {
            lan.or(remote)
        };
        if let Some(uri) = endpoint {
            return devices::command(c, "device.pair", devices, Some(uri), self.english);
        }
        self.settings(c, local)
    }

    fn settings(&mut self, c: &Client, local: Option<Local>) -> Result<View> {
        let title = self.t("手机配对与设备", "Phone pairing & devices");
        let mut view = if let Some(local) = local {
            let active = local.core.lan;
            let selected = active
                .or(self.selected)
                .filter(|ip| local.adapters.iter().any(|(addr, _)| addr == ip))
                .or_else(|| local.adapters.first().map(|(ip, _)| *ip));
            self.selected = selected;
            let hint = if let Some(url) = &local.active {
                format!(
                    "{}\n{}",
                    url,
                    self.t(
                        "已开启指定网卡访问，仅限可信网络。",
                        "Enabled on a single interface. Use trusted networks only."
                    )
                )
            } else if active.is_some() {
                self.t("原网卡不可用，请切换网卡或恢复仅本机访问。","The configured adapter is unavailable. Switch adapter or return to local-only.").into()
            } else if selected.is_some() {
                self.t("手机与电脑连同一可信网络。选择网卡，开启局域网访问后扫码。","Use the same trusted network on both devices. Choose an adapter and enable LAN access.").into()
            } else {
                self.t(
                    "未找到可用的私网网卡。请检查网络后刷新。",
                    "No private adapter was found. Check your network and refresh.",
                )
                .into()
            };
            let mut v = View::new(title, hint);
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
                    .into_iter()
                    .map(|(ip, name)| (ip.to_string(), format!("{name}  ·  {ip}")))
                    .collect();
                v = v.choice(
                    "lan.adapter",
                    self.t("网络接口", "Network adapter"),
                    &selected.to_string(),
                    options,
                );
            }
            if local.active.is_some() {
                v = v.action("lan.direct", self.t("局域网扫码配对", "Pair over LAN"));
            }
            v
        } else {
            View::new(title,self.t("当前内核不支持从此处更改监听。手机端请使用指向同一内核的 HTTPS 地址。","This Core cannot be configured here. Use an HTTPS address that reaches the same Core."))
        };
        view = view.section(self.t("跨网络连接", "Remote access")).input(
            "mobile",
            self.t("手机访问地址", "Phone URL"),
            "https://",
        );
        if let Some(remote) = https(c) {
            view = view.action(
                "lan.https",
                format!(
                    "{} · {}",
                    self.t("HTTPS 配对", "Pair via HTTPS"),
                    crate::clean(&remote, 92)
                ),
            );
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
        self.review = Some((core, target));
        Ok(
            View::new(self.t("确认监听变更", "Review access change"), body)
                .confirm(
                    "lan.apply",
                    format!(
                        "{} {next}",
                        self.t("重启内核并监听", "Restart Core and listen on")
                    ),
                )
                .action("lan.access", self.t("取消", "Cancel")),
        )
    }
}

fn progress(step: Step, address: SocketAddrV4, elapsed: u64, english: bool) -> View {
    let (zh, en) = match step {
        Step::Check => ("检查网卡与会话", "Checking adapter and sessions"),
        Step::Restart => ("请求内核重启", "Requesting Core restart"),
        Step::Verify => ("等待新监听就绪", "Waiting for new listener"),
        Step::Recover => ("核对结果与恢复配置", "Checking result and recovery"),
        Step::Pair => ("正在生成配对码", "Preparing pairing code"),
    };
    let (title, body) = if english {
        (
            "Network settings",
            format!(
                "{en}  ·  {elapsed}s\n{address}\nThis page updates automatically. Keep the plugin running."
            ),
        )
    } else {
        (
            "网络设置",
            format!(
                "{zh}  ·  已用 {elapsed} 秒\n目标地址：{address}\n状态会自动更新。可关闭此页，请保持插件运行。"
            ),
        )
    };
    View::new(title, body).poll("lan.progress")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn progress_shows_real_stage_and_time_without_manual_refresh() {
        let address = "127.0.0.1:3001".parse().unwrap();
        for (step, label) in [(Step::Verify, "等待新监听"), (Step::Recover, "恢复配置")] {
            let v = progress(step, address, 12, false);
            assert!(
                v.0.body.contains(label)
                    && v.0.body.contains("12 秒")
                    && v.0.body.contains("127.0.0.1:3001")
            );
            assert!(v.0.actions.is_empty());
            assert_eq!(v.1.poll.as_deref(), Some("lan.progress"));
        }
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
    fn shared_range_is_bounded() {
        for (octet, valid) in [(63, false), (64, true), (127, true), (128, false)] {
            assert_eq!(shared_range(Ipv4Addr::new(100, octet, 0, 0)), valid);
        }
    }
}
