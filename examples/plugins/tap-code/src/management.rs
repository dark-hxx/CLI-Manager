#![cfg(windows)]
use crate::{App, Client, View, lan, local};
use anyhow::{Context, Result, ensure};
use std::net::{Ipv4Addr, SocketAddrV4};

/// A preview, never a write. Pin the disk address as well as the chosen target.
pub(super) struct Start {
    saved: SocketAddrV4,
    pub target: SocketAddrV4,
    adapters: Vec<(Ipv4Addr, String)>,
    unavailable: Option<Ipv4Addr>,
}

impl Start {
    fn preview(
        saved: SocketAddrV4,
        prior: Option<Self>,
        adapters: Vec<(Ipv4Addr, String)>,
    ) -> Self {
        let requested = prior
            .filter(|p| p.saved == saved)
            .map_or(saved, |p| p.target);
        let ip = *requested.ip();
        let mut adapters = lan::ordered_adapters(adapters, Some(ip), &serde_json::Value::Null);
        adapters.truncate(23); // reserve one slot for local-only
        let missing =
            |a: Ipv4Addr| a != Ipv4Addr::LOCALHOST && !adapters.iter().any(|(v, _)| *v == a);
        let unavailable = [ip, *saved.ip()].into_iter().find(|a| missing(*a));
        let target = if missing(ip) {
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, saved.port())
        } else {
            requested
        };
        Self {
            saved,
            target,
            adapters,
            unavailable,
        }
    }

    pub(super) fn select(&mut self, value: &str) -> Result<()> {
        let ip = value.parse::<Ipv4Addr>()?;
        ensure!(
            ip == Ipv4Addr::LOCALHOST || self.adapters.iter().any(|(v, _)| *v == ip),
            "请刷新网卡 / Refresh adapters"
        );
        self.target.set_ip(ip);
        Ok(())
    }

    fn action(&self) -> &'static str {
        if self.saved == self.target {
            "component.start"
        } else {
            "component.listen"
        }
    }

    pub fn controls(&self, mut card: View, english: bool) -> View {
        let t = |zh: &'static str, en: &'static str| if english { en } else { zh };
        if let Some(ip) = self.unavailable {
            card.0.body.push_str(&format!(
                "\n{ip} {}",
                t(
                    "不可用，请选择其他网卡或仅本机。",
                    "is unavailable. Choose another adapter or local only."
                )
            ));
        }
        if self.saved != self.target {
            card.0.body.push_str(t(
                "\n确认启动才保存新地址。",
                "\nThe new address is saved only on confirmation.",
            ));
        }
        let mut options = vec![(
            Ipv4Addr::LOCALHOST.to_string(),
            t("仅本机 · 127.0.0.1", "Local only · 127.0.0.1").into(),
        )];
        options.extend(
            self.adapters
                .iter()
                .map(|(ip, name)| (ip.to_string(), format!("{name} · {ip}"))),
        );
        let label = if self.saved == self.target {
            t("启动内核", "Start Core").to_owned()
        } else {
            format!("{} · {}", t("切换并启动", "Switch and start"), self.target)
        };
        card.choice(
            "start.adapter",
            t("监听网卡", "Listen on"),
            &self.target.ip().to_string(),
            options,
        )
        .confirm(self.action(), label)
        .action("start.refresh", t("刷新网卡", "Refresh adapters"))
    }
}

impl App {
    pub fn management(&mut self, stopped: bool) {
        let prior = self.start.take();
        if !stopped {
            return;
        }
        let Ok(saved) = Client::load() else { return };
        if let Ok(addr) = local::offline() {
            if saved
                .as_ref()
                .is_some_and(|c| c.base != format!("http://127.0.0.1:{}", addr.port()))
            {
                return;
            }
            self.start = Some(Start::preview(addr, prior, lan::interfaces()));
        }
    }

    pub fn service_request(&mut self, action: &str) -> Result<crate::Reply> {
        ensure!(
            self.service_pending.is_none() && !self.sync.busy(),
            "操作进行中 / Busy"
        );
        if action != "component.restart" {
            self.updates.switch = None;
        }
        let mut pair = false;
        let mut ticket = match action {
            "component.start" | "component.listen" if self.start.is_some() => {
                let plan = self
                    .start
                    .take()
                    .context("请重新检查监听 / Check listener again")?;
                ensure!(
                    action == plan.action() && local::offline()? == plan.saved,
                    "监听已变化，请刷新 / Listener changed. Refresh first."
                );
                local::Ticket::start(plan.saved, plan.target)
            }
            "component.restart" => local::Ticket::online(
                self.detected.take().context("请重新检测 / Check again")?,
                None,
            )?,
            "component.listen" => {
                let (core, ip, _) = self
                    .network
                    .review
                    .take()
                    .context("请重新选择网卡 / Select adapter again")?;
                pair = ip.is_some();
                local::Ticket::online(core, Some(ip))?
            }
            _ => anyhow::bail!("Unexpected operation"),
        };
        if action == "component.restart"
            && let Some(plan) = &self.updates.switch
        {
            ensure!(
                plan.ready(),
                "待切换版本已变化，请刷新 / Staged release changed"
            );
            ticket.switch = Some(plan.clone());
        }
        let request = serde_json::to_value(ticket)?;
        self.service_pending = Some(pair);
        Ok(crate::Reply::Component(request))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_tunnel_offers_local_and_wifi_without_automatic_exposure() {
        let old = "100.80.90.7:3210".parse().unwrap();
        let wlan = ("192.168.1.2".parse().unwrap(), "WLAN".to_owned());
        let mut start = Start::preview(old, None, vec![wlan.clone()]);
        assert_eq!(start.unavailable, Some(*old.ip()));
        assert_eq!(start.target.to_string(), "127.0.0.1:3210");
        assert!(start.select("0.0.0.0").is_err());
        assert!(start.select("100.80.90.7").is_err());
        start.select("192.168.1.2").unwrap();
        let start = Start::preview(old, Some(start), vec![wlan]);
        assert_eq!(start.target.to_string(), "192.168.1.2:3210");
        let view = start.controls(View::new("Core", ""), true);
        assert!(
            view.0
                .actions
                .iter()
                .any(|a| a.id == "component.listen" && a.confirm)
        );
        assert!(view.0.actions.iter().any(|a| a.id == "start.refresh"));
        assert!(view.0.body.contains("100.80.90.7"));
        let start = Start::preview(old, Some(start), vec![]);
        assert_eq!(start.target.to_string(), "127.0.0.1:3210");
        assert_eq!(start.unavailable.unwrap().to_string(), "192.168.1.2");
    }

    #[test]
    fn unchanged_adapter_keeps_start_and_is_not_truncated() {
        let saved = "100.80.90.7:3001".parse::<SocketAddrV4>().unwrap();
        let mut adapters: Vec<_> = (1..40)
            .map(|n| (Ipv4Addr::new(10, 0, 0, n), format!("LAN {n}")))
            .collect();
        adapters.push((*saved.ip(), "VPN".into()));
        let start = Start::preview(saved, None, adapters);
        assert_eq!(start.action(), "component.start");
        assert_eq!(start.target, saved);
        let view = start.controls(View::new("Core", ""), false);
        let crate::sdk::Control::Choice {
            options, selected, ..
        } = &view.1.controls[0]
        else {
            panic!()
        };
        assert_eq!(options.len(), 24);
        assert_eq!(selected, "100.80.90.7");
        assert!(options.iter().any(|o| &o.value == selected));
    }
}
