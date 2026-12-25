//! Native command replies are data, not executable commands or arbitrary UI.
use super::{Item, Pick, Popup, Row, Status, Workspace};
use crate::{
    plugins::{
        capabilities::{INLINE, SELECTION},
        contributions::label,
        exchange::SyncScope,
        services::{PanelAction, PanelSpec},
    },
    style::*,
};
use gpui::{Bounds, Context, ScrollHandle, canvas, div, fill, point, prelude::*, px, rgb, size};
use qrcodegen::{QrCode, QrCodeEcc};
use std::sync::Arc;

pub(super) struct Content {
    pub(super) body: String,
    pub(super) code: Option<Arc<QrCode>>,
    scroll: ScrollHandle,
}

impl Popup {
    pub(super) fn panel(
        item: &Item,
        project: Option<u64>,
        spec: PanelSpec,
        close: &str,
    ) -> Option<Self> {
        let live = spec.live;
        let code = spec
            .qr
            .map(|payload| QrCode::encode_text(&payload, QrCodeEcc::Medium).map(Arc::new))
            .transpose()
            .ok()?;
        let mut rows = spec
            .actions
            .into_iter()
            .map(|action| Row {
                label: action.label.clone(),
                glyph: if action.paste {
                    "Copy"
                } else if action.confirm {
                    CHECK
                } else {
                    ""
                },
                pick: Pick::Panel(action),
            })
            .collect::<Vec<_>>();
        rows.push(Row {
            label: close.into(),
            glyph: "X",
            pick: Pick::Close,
        });
        let mut popup = Self::new(item, project, spec.title, None, rows);
        if let Some(mut live) = live {
            let dashboard = live.dashboard.take();
            popup.add_controls(live);
            if let Some(layout) = dashboard {
                popup.set_dashboard(layout)?;
            }
        }
        popup.panel = Some(Content {
            body: spec.body,
            code,
            scroll: ScrollHandle::default(),
        });
        Some(popup)
    }
}

impl Content {
    pub(super) fn view(
        &self,
        p: Theme,
        remaining: Option<u64>,
        expired: &'static str,
        viewport: gpui::Size<gpui::Pixels>,
    ) -> impl IntoElement + use<> {
        let qr_size = if viewport.height < px(650.) || viewport.width < px(540.) {
            168.
        } else {
            208.
        };
        let height = if self.code.is_some() { qr_size } else { 132. };
        row()
            .flex_none()
            .m(px(6.))
            .rounded(px(9.))
            .p(px(14.))
            .gap(px(14.))
            .bg(rgb(p.panel))
            .when_some(
                self.code.clone().filter(|_| remaining != Some(0)),
                |r, code| r.child(qr_view(code, qr_size)),
            )
            .when(!self.body.is_empty() || remaining.is_some(), |r| {
                r.child(
                    col()
                        .gap(px(6.))
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .id("plugin-panel-text")
                                .max_h(px(height - if remaining.is_some() { 26. } else { 0. }))
                                .track_scroll(&self.scroll)
                                .overflow_y_scroll()
                                .pr(px(12.))
                                .child(
                                    text(&self.body, 13., p.text)
                                        .line_height(px(21.))
                                        .whitespace_normal(),
                                ),
                        )
                        .child(scroll_hint(&self.scroll, p))
                        .when_some(remaining, |d, seconds| {
                            d.child(if seconds == 0 {
                                text(expired, 13., p.red)
                            } else {
                                text(
                                    format!("{:02}:{:02}", seconds / 60, seconds % 60),
                                    14.,
                                    p.accent,
                                )
                            })
                        }),
                )
            })
    }
}

// Four-module quiet zone, integral device-pixel modules and no persistent image cache.
pub(super) fn qr_view(code: Arc<QrCode>, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            window.paint_quad(fill(bounds, rgb(0xffffff)));
            let scale = window.scale_factor();
            let n = code.size();
            let span = f32::from(bounds.size.width) * scale;
            let step = (span / (n + 8) as f32).floor();
            let margin = (span - n as f32 * step) / 2.;
            let pixel = |offset, i: i32| {
                px(((f32::from(offset) * scale + margin).round() + i as f32 * step) / scale)
            };
            for y in 0..n {
                let mut x = 0;
                while x < n {
                    if !code.get_module(x, y) {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    while x < n && code.get_module(x, y) {
                        x += 1;
                    }
                    let rect = Bounds::new(
                        point(pixel(bounds.left(), start), pixel(bounds.top(), y)),
                        size(px((x - start) as f32 * step / scale), px(step / scale)),
                    );
                    window.paint_quad(fill(rect, rgb(0x000000)));
                }
            }
        },
    )
    .size(px(side))
    .flex_none()
}

#[derive(PartialEq, Eq)]
pub(super) struct ProviderStamp {
    id: u64,
    name: String,
    tool: &'static str,
}

impl Workspace {
    pub(super) fn action_provider(&self, action: &str) -> Option<ProviderStamp> {
        use crate::model::Tool;
        let (tool, title) = match action {
            "workspace.import.codex" | "workspace.route.codex" => (Tool::Codex, "Codex"),
            "workspace.import.claude" | "workspace.route.claude" => (Tool::Claude, "Claude"),
            _ => return None,
        };
        let project = self.project().filter(|p| p.ssh.is_none())?;
        let provider = self.prefs.provider(project, tool)?;
        if action.starts_with("workspace.route.") && !self.prefs.can_route(tool, provider.id) {
            return None;
        }
        label(&provider.name, 256).then(|| ProviderStamp {
            id: provider.id,
            name: provider.name.clone(),
            tool: title,
        })
    }

    pub(super) fn pick_panel_action(
        &mut self,
        owner: (String, String, Status),
        action: PanelAction,
        live: Option<&super::live::State>,
        cx: &mut Context<Self>,
    ) {
        let import = action.id.starts_with("workspace.import.");
        if import && (action.paste || !action.confirm) {
            return;
        }
        if !action.paste && !action.confirm {
            self.submit_panel_action(owner, action.id, false, cx);
            return;
        }
        let Some(item) = self.plugins.items.iter().find(|item| {
            item.manifest.id == owner.0 && item.manifest.version == owner.1 && item.active()
        }) else {
            return;
        };
        let selection = item.manifest.requests(SELECTION);
        #[cfg(windows)]
        if selection && import {
            use crate::model::Tool;
            let (tool, key) = match action.id.as_str() {
                "workspace.import.codex" => (Tool::Codex, "codex"),
                "workspace.import.claude" => (Tool::Claude, "claude"),
                _ => return,
            };
            let Some(names) = live.and_then(|v| v.profile_names.get(key)).filter(|_| {
                crate::plugins::profile_import::approved(&owner.0).is_some()
                    && item.manifest.requests(crate::plugins::capabilities::IMPORT)
            }) else {
                self.show(
                    self.t(
                        "无法核对内核配置，请刷新",
                        "Cannot verify Core profiles. Refresh.",
                    ),
                    cx,
                );
                return;
            };
            let mut dialog = Popup::confirm(
                item,
                self.project_id(),
                self.t("选择供应商", "Select providers"),
                String::new(),
                self.t("确认导入", "Import"),
                PLAY,
                Pick::Submit {
                    id: action.id,
                    paste: false,
                    provider: None,
                    scope: None,
                },
            );
            dialog.providers = Some(super::providers::Picker::new(
                &self.prefs,
                tool,
                names,
                self.lang(),
            ));
            self.plugins.popup = Some(dialog);
            return;
        }
        let provider = self.action_provider(&action.id);
        if action.id.starts_with("workspace.route.") && provider.is_none() {
            self.show(
                self.t(
                    "请先为当前项目选择可用的本地供应商",
                    "Choose a usable local provider first",
                ),
                cx,
            );
            return;
        }
        if import && (selection || provider.is_none()) {
            self.show(
                self.t("没有可导入的项目供应商", "No eligible project provider"),
                cx,
            );
            return;
        }
        let scope = if item.manifest.requests(INLINE)
            && (selection
                || item
                    .manifest
                    .requests(crate::plugins::capabilities::MANAGED)
                || item
                    .manifest
                    .requests(crate::plugins::capabilities::LEGACY_MANAGED))
            && matches!(action.id.as_str(), "workspace.sync" | "workspace.all")
        {
            if action.paste || !action.confirm {
                return;
            }
            match SyncScope::capture(&self.prefs, self.project_id(), &action.id) {
                Ok(mut scope) => {
                    if selection && action.id == "workspace.all" {
                        let Some(hints) = live else {
                            return;
                        };
                        scope.prepare_picker(&hints.bound_projects);
                    }
                    Some(scope)
                }
                Err(error) => {
                    self.show(error.to_string(), cx);
                    return;
                }
            }
        } else {
            None
        };
        let (title, accept) = if scope.is_some() {
            (
                self.t("确认同步项目？", "Sync these projects?"),
                self.t("同步并绑定", "Sync and bind"),
            )
        } else if action.paste {
            (
                self.t(
                    "将当前剪贴板文字发送给以下插件？",
                    "Send clipboard text to this plugin?",
                ),
                self.t("仅发送一次", "Send once"),
            )
        } else {
            (
                self.t("确认插件操作？", "Confirm plugin action?"),
                self.t("确认执行", "Run action"),
            )
        };
        let notice = crate::plugins::exchange::notice(&action.id, self.lang()).unwrap_or("");
        let subtitle = if let Some(scope) = &scope {
            scope.describe(&owner.0, self.lang())
        } else if let Some(provider) = &provider {
            let notice = if action.id.starts_with("workspace.route.") {
                format!("{}\n{notice}", action.label)
            } else {
                notice.to_owned()
            };
            format!(
                "{} · {}\n{}  ·  {}  (#{})\n\n{notice}",
                owner.0,
                self.t("本机授权", "Local access"),
                provider.tool,
                provider.name,
                provider.id
            )
        } else {
            format!("{}\n{}\n{}", owner.0, notice, action.label)
        };
        let mut dialog = Popup::confirm(
            item,
            self.project_id(),
            title,
            subtitle,
            accept,
            PLAY,
            Pick::Submit {
                id: action.id,
                paste: action.paste,
                provider,
                scope,
            },
        );
        dialog.init_project_search(cx);
        self.plugins.popup = Some(dialog);
    }

    pub(super) fn submit_panel_action(
        &mut self,
        owner: (String, String, Status),
        id: String,
        paste: bool,
        cx: &mut Context<Self>,
    ) {
        let text = if paste {
            let Some(text) = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .filter(|s| label(s, 4096))
            else {
                self.show(
                    self.t(
                        "未发送，请先复制单行文本（最多 4096 字节）",
                        "Not sent. Copy a single line of text (up to 4096 bytes).",
                    ),
                    cx,
                );
                return;
            };
            Some(text)
        } else {
            None
        };
        if self.plugins.popup.is_none()
            && crate::plugins::exchange::notice(&id, self.lang()).is_some()
            && let Some(item) = self
                .plugins
                .items
                .iter()
                .find(|item| item.manifest.id == owner.0)
        {
            let spec = PanelSpec {
                title: self.t("正在核对配置", "Checking settings").into(),
                body: self
                    .t(
                        "正在等待服务响应，请勿重复操作。关闭不会取消任务。",
                        "Waiting for the service. Closing does not cancel.",
                    )
                    .into(),
                actions: vec![],
                live: None,
                qr: None,
            };
            self.plugins.popup =
                Popup::panel(item, self.project_id(), spec, self.t("关闭", "Close"));
        }
        self.invoke_panel_action(owner.0, owner.1, id, text, cx);
    }
}

#[cfg(test)]
fn demo_item() -> Item {
    Item {
        origin: Default::default(),
        manifest: serde_json::from_value(serde_json::json!({
            "id":"demo.panel","name":"Demo","type":"native","version":"1.0.0",
            "target":"windows-x64","apiVersion":1,"entry":"bin/plugin.exe",
            "files":{},"permissions":[]
        }))
        .unwrap(),
        enabled: true,
        status: Status::Running(23),
        values: Default::default(),
        previous: None,
        usage: None,
    }
}

#[test]
fn dashboard_navigation_follows_visible_columns_and_never_retargets_an_approval() {
    let item = demo_item();
    let make = |label: &str| {
        let spec = serde_json::from_value(serde_json::json!({
            "title":"Demo","body":"",
            "actions":[{"id":"approve","label":label,"confirm":true},{"id":"start","label":"Start"}],
            "live":{"controls":[{"id":"mode","type":"toggle","label":"Enable","on":true}],
              "dashboard":{"sections":[
                {"side":"right","title":"Remote","items":["approve"]},
                {"side":"left","title":"Local","items":["start","mode"]}
              ]}
            }
        })).unwrap();
        Popup::panel(&item, Some(9), spec, "Close").unwrap()
    };
    let mut p = make("A");
    assert_eq!(p.rows[p.cursor].label, "Start");
    p.switch_column(true);
    assert_eq!(p.rows[p.cursor].label, "A");
    p.switch_column(false);
    assert_eq!(p.cursor, 0);
    p.switch_column(true);
    let mut refreshed = make("A");
    refreshed.resume_refresh(p);
    assert_eq!(refreshed.cursor, 2);
    let mut changed = make("B");
    changed.resume_refresh(refreshed);
    assert!(matches!(changed.rows[changed.cursor].pick, Pick::Close));
}

#[test]
fn qr_only_panel_is_dismissible_and_tied_to_project_and_running_process() {
    let mut item = demo_item();
    let spec = PanelSpec {
        title: "Pair".into(),
        body: String::new(),
        qr: Some("q".repeat(512)),
        live: None,
        actions: Vec::new(),
    };
    let popup = Popup::panel(&item, Some(9), spec, "Close").unwrap();
    assert_eq!(popup.project, Some(9));
    assert!(matches!(popup.rows[popup.cursor].pick, Pick::Close));
    let code = popup.panel.as_ref().unwrap().code.as_ref().unwrap();
    assert!((code.size() + 8) * 2 <= 224);
    assert!(popup.matches(&item));
    item.status = Status::Running(24);
    assert!(!popup.matches(&item));
}
