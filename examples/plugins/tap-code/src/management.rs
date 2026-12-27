use crate::{App, View};
#[cfg(windows)]
use crate::{Client, local};
#[cfg(windows)]
use anyhow::{Context, Result, ensure};

impl App {
    #[cfg(not(windows))]
    pub fn management(&mut self, _: &mut View) {}

    #[cfg(windows)]
    pub fn management(&mut self, v: &mut View) {
        self.start_address = None;
        let Ok(saved) = Client::load() else { return };
        if let Ok(addr) = local::offline() {
            if saved
                .as_ref()
                .is_some_and(|c| c.base != format!("http://127.0.0.1:{}", addr.port()))
            {
                return;
            }
            self.start_address = Some(addr);
            let label = format!(
                "{} {addr}",
                self.t("启动本机内核 · 监听", "Start Core · listen on")
            );
            v.0.actions.insert(
                0,
                crate::PanelAction {
                    id: "component.start".into(),
                    label,
                    confirm: true,
                    paste: false,
                },
            );
            if !addr.ip().is_loopback() {
                v.0.body = crate::clean(&v.0.body, 395).replace("  ", " ");
                v.0.body.push_str(self.t(
                    "\n仅在可信网络启动，HTTP 明文传输。",
                    "\nTrusted networks only: unencrypted HTTP.",
                ));
            }
        }
    }

    #[cfg(windows)]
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
            "component.start" => local::Ticket::start(
                self.start_address
                    .take()
                    .context("请重新检查监听 / Check listener again")?,
            ),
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
