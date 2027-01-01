//! 远程插件推送的事件，按前缀交给对应功能。
use super::{RemoteHookSignal, RemoteTabMeta};
use crate::{plugins::remote_bridge::BridgeEvent, workspace::Workspace};
use gpui::Context;

impl Workspace {
    pub(crate) fn on_remote_event(
        &mut self,
        plugin_id: &str,
        ev: BridgeEvent,
        cx: &mut Context<Self>,
    ) {
        let BridgeEvent { event, data } = ev;
        if event == super::project_write::EVENT {
            return self.on_project_write(plugin_id, data, cx);
        }
        match event.split('.').next().unwrap_or_default() {
            "telemetry" => {
                if let Ok(signal) = serde_json::from_value::<RemoteHookSignal>(data) {
                    self.on_remote_hook(plugin_id, signal, cx);
                }
            }
            _ => {
                if self.remote.apply_event(plugin_id, &event, &data) {
                    self.sync_remote_hosts(plugin_id);
                    cx.notify();
                }
            }
        }
    }

    fn on_remote_hook(
        &mut self,
        plugin_id: &str,
        signal: RemoteHookSignal,
        cx: &mut Context<Self>,
    ) {
        let same = |meta: &RemoteTabMeta| {
            meta.plugin_id == plugin_id
                && meta.host_id == signal.host_id
                && meta.session_id == signal.session_id
        };
        let Some(meta) = self
            .tabs
            .iter()
            .filter_map(|t| t.remote.as_ref())
            .find(|m| same(m))
        else {
            return;
        };
        if let Ok(mut log) = meta.log_buffer.write() {
            log.set_parent_hint(signal.native_parent);
        }
        self.refresh_linked_estimate();
        cx.notify();
    }
}
