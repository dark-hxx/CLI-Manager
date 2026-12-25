use crate::{App, View};
#[cfg(windows)]
use crate::{Client, local};
#[cfg(windows)]
use anyhow::{Context, Result};

impl App {
    #[cfg(not(windows))]
    pub fn management(&mut self, _: &mut View) {}

    #[cfg(windows)]
    pub fn management(&mut self, v: &mut View) {
        self.start_address = None;
        let Ok(saved) = Client::load() else { return };
        let Some(core) = local::discover() else {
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
            return;
        };
        if !saved.is_some_and(|c| c.base == core.base)
            || !core.can_authorize()
            || !v
                .0
                .actions
                .iter()
                .any(|a| a.id == "impact" || a.id == "status")
        {
            return;
        }
        self.detected = Some(core);
        for (id, label) in [
            (
                "component.restart",
                self.t("重启本机内核", "Restart local Core"),
            ),
            ("component.stop", self.t("停止本机内核", "Stop local Core")),
        ] {
            v.0.actions.push(crate::PanelAction {
                id: id.into(),
                label: label.into(),
                confirm: true,
                paste: false,
            });
        }
    }

    #[cfg(windows)]
    pub fn component_finished(&mut self, error: Option<String>) -> Result<Option<View>> {
        let mut op = self
            .operation
            .take()
            .context("操作已失效 / Operation expired")?;
        let saved = Client::load()?;
        if !op.complete(saved.as_ref(), error)? {
            self.operation = Some(op);
            return Ok(None);
        }
        self.devices = Default::default();
        self.network = Default::default();
        if local::discover().is_none() {
            return Ok(Some(View::new(
                self.t("内核已停止", "Core stopped"),
                self.t(
                    "保留授权、绑定和历史。",
                    "Authorizations, bindings and history retained.",
                ),
            )));
        }
        if op.pair_after() {
            return self.handle("lan.direct", None).map(Some);
        }
        let mut v = self.handle("home", None)?;
        if v.0.actions.iter().any(|a| a.id == "status") {
            v.0.title = self
                .t(
                    "内核已就绪 · 已核实连接",
                    "Core ready · connection verified",
                )
                .into()
        }
        Ok(Some(v))
    }
}
