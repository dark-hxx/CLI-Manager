use super::{Action, Item, Status, host::Host, registry::Preview};
use crate::{
    settings::Section,
    workspace::{Page, Workspace},
};
use anyhow::{Result, ensure};
use gpui::{AppContext, Context, PathPromptOptions, Task};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

type SharedHost = Arc<Mutex<Host>>;

#[derive(Default)]
pub(crate) struct Panel {
    pub items: Vec<Item>,
    pub status_scroll: gpui::ScrollHandle,
    pub preview: Option<Preview>,
    pub busy: bool,
    pub error: Option<String>,
    pub confirm: Option<String>,
    host: Option<SharedHost>,
    monitor: Option<Task<()>>,
    epoch: u64,
}

enum Job {
    Inspect(PathBuf),
    Apply(Action),
    Invoke(super::Shortcut),
}

impl Panel {
    pub(crate) fn leave(&mut self, cx: &mut Context<Workspace>) {
        self.epoch += 1;
        self.confirm = None;
        self.discard_preview(cx);
    }

    fn discard_preview(&mut self, cx: &mut Context<Workspace>) {
        if let Some(staged) = self.preview.take() {
            cx.background_spawn(async move {
                drop(staged);
            })
            .detach();
        }
    }
}

impl Workspace {
    fn on_plugin_page(&self) -> bool {
        self.page == Page::Settings && self.section == Section::LocalPlugins && !self.restoring
    }
    pub(crate) fn plugin_cancel(&mut self, cx: &mut Context<Self>) {
        self.plugins.discard_preview(cx);
        self.plugins.error = None;
        cx.notify();
    }

    pub(crate) fn plugin_import(&mut self, cx: &mut Context<Self>) {
        if self.picking
            || self.plugins.busy
            || self.plugins.preview.is_some()
            || !self.provider_writable(cx)
        {
            return;
        }
        self.picking = true;
        self.plugins.confirm = None;
        let epoch = self.plugins.epoch;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                self.t("选择 .fdplug 插件包", "Choose a .fdplug package")
                    .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            let selected = rx.await;
            let _ = view.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                if !ui.on_plugin_page() || epoch != ui.plugins.epoch {
                    return;
                }
                match selected {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            ui.run_plugin_job(Job::Inspect(path), cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        ui.plugins.error =
                            Some(ui.t("选择文件失败", "Could not select file").into())
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn invoke_plugin(&mut self, shortcut: super::Shortcut, cx: &mut Context<Self>) {
        if self.plugins.busy || self.plugins.preview.is_some() {
            self.show(
                self.t("请先完成插件操作", "Finish the current plugin action first"),
                cx,
            );
            return;
        }
        self.run_plugin_job(Job::Invoke(shortcut), cx);
    }

    pub(crate) fn plugin_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if let Action::Uninstall(id) = &action
            && self.plugins.confirm.as_ref() != Some(id)
        {
            return;
        }
        self.run_plugin_job(Job::Apply(action), cx);
    }

    fn run_plugin_job(&mut self, job: Job, cx: &mut Context<Self>) {
        if self.plugins.busy
            || self.restoring
            || self.plugins.preview.is_some() != matches!(job, Job::Apply(Action::Install))
        {
            return;
        }
        if !matches!(job, Job::Apply(Action::Refresh)) && !self.provider_writable(cx) {
            return;
        }
        let invoking = matches!(job, Job::Invoke(_));
        let success = match &job {
            Job::Apply(Action::Install) => Some(self.t(
                "插件已安装，需手动启用",
                "Installed. Enable the plugin to use it.",
            )),
            Job::Apply(Action::Uninstall(_)) => Some(self.t(
                "已卸载，插件数据已保留",
                "Uninstalled. Plugin data retained.",
            )),
            Job::Apply(Action::Ping(_)) => {
                Some(self.t("IPC 检测通过：pong", "IPC check passed: pong"))
            }
            _ => None,
        };
        let writable = self.workspace_writable();
        let state = &mut self.plugins;
        state.busy = true;
        state.error = None;
        state.confirm = None;
        state.monitor = None;
        let epoch = state.epoch;
        let existing = state.host.clone();
        let preview = state.preview.take();
        let request = cx.background_spawn(async move {
            let host = match existing {
                Some(h) => h,
                None => Arc::new(Mutex::new(Host::open()?)),
            };
            let mut service = host
                .lock()
                .map_err(|_| anyhow::anyhow!("插件服务不可用 / Plugin service unavailable"))?;
            let mut message = None;
            let result = match job {
                Job::Invoke(shortcut) => service.invoke(shortcut, writable).map(|text| {
                    message = Some(text);
                    None
                }),
                Job::Inspect(path) => {
                    ensure!(writable, "工作区只读 / Read-only workspace");
                    service.inspect(&path).map(Some)
                }
                Job::Apply(action) => service.apply(action, preview, writable).map(|()| None),
            };
            let items = service.items();
            drop(service);
            Ok::<_, anyhow::Error>((host, items, result, message))
        });
        cx.spawn(async move |view, cx| {
            let response = request.await;
            let _ = view.update(cx, |ui, cx| {
                let current = ui.on_plugin_page() && epoch == ui.plugins.epoch;
                ui.plugins.busy = false;
                let result: Result<_> = response.and_then(|(host, items, result, message)| {
                    if let Some(message) = message {
                        ui.show(message, cx);
                    }
                    ui.plugins.host = Some(host);
                    ui.plugins.items = items;
                    result
                });
                match result {
                    Ok(candidate) => {
                        ui.plugins.preview = candidate;
                        if !current {
                            ui.plugins.discard_preview(cx);
                        }
                        if let Some(text) = success {
                            ui.show(text, cx);
                        }
                    }
                    Err(error) => {
                        ui.plugins.error = Some(format!("{error:#}"));
                        if invoking {
                            ui.show(format!("{error:#}"), cx);
                        } else if !current {
                            ui.show(
                                ui.t("本地插件操作失败", "Local plugin operation failed"),
                                cx,
                            );
                        }
                    }
                }
                ui.monitor_plugins(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn monitor_plugins(&mut self, cx: &mut Context<Self>) {
        if !self
            .plugins
            .items
            .iter()
            .any(|i| matches!(i.status, Status::Running(_)))
        {
            return;
        }
        let Some(host) = self.plugins.host.clone() else {
            return;
        };
        self.plugins.monitor = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let service = host.clone();
                let changed = cx
                    .background_executor()
                    .spawn(async move {
                        let mut host = service.lock().ok()?;
                        host.poll().then(|| host.items())
                    })
                    .await;
                if let Some(items) = changed {
                    let running = items.iter().any(|i| matches!(i.status, Status::Running(_)));
                    if view
                        .update(cx, |ui, cx| {
                            ui.plugins.items = items;
                            cx.notify();
                        })
                        .is_err()
                        || !running
                    {
                        break;
                    }
                }
            }
        }));
    }
}
