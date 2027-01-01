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

// The host owns consent verbs. Only extend a known verb with a short matching
// label, never let a plugin replace an approval button with e.g. "Cancel".
fn approval_action<'a>(id: &str, label: &'a str, lang: crate::model::Language) -> &'a str {
    let verb = match id {
        "component.stop" => lang.t("停止", "Stop"),
        "component.start" => lang.t("启动", "Start"),
        "component.restart" => lang.t("重启", "Restart"),
        "component.uninstall" => lang.t("卸载", "Uninstall"),
        "component.upgrade" => lang.t("更新并重启", "Update and restart"),
        "component.update" => lang.t("更新", "Update"),
        "component.install" => lang.t("安装", "Install"),
        "component.check" => lang.t("检查更新", "Check"),
        _ => return lang.t("确认", "Confirm"),
    };
    let short = label.split(" · ").next().unwrap_or_default();
    if short.starts_with(verb) && short.chars().count() <= 20 {
        short
    } else {
        verb
    }
}

impl Workspace {
    pub(super) fn pick_panel_action(
        &mut self,
        owner: (String, String, Status),
        action: PanelAction,
        live: Option<&super::live::State>,
        cx: &mut Context<Self>,
    ) {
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
                        scope.collapsed_folders = self
                            .prefs
                            .folders
                            .iter()
                            .filter(|f| f.collapsed)
                            .map(|f| f.id)
                            .collect();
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
        let name = item.manifest.display_name(self.lang());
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
            let accept = approval_action(&action.id, &action.label, self.lang());
            (action.label.as_str(), accept)
        };
        let question = if title == action.label && !title.ends_with(['?', '？']) {
            format!("{title}{}", self.t("？", "?"))
        } else {
            title.to_owned()
        };
        let notice = crate::plugins::exchange::notice(&action.id, self.lang()).unwrap_or("");
        let subtitle = if let Some(scope) = &scope {
            scope.describe(name, self.lang())
        } else {
            let mut lines = Vec::new();
            if !notice.is_empty() {
                lines.push(notice.to_owned());
            }
            if action.label != title && action.label != accept {
                lines.push(action.label.clone());
            }
            if live.is_none() {
                lines.push(format!("{name} · v{}", owner.1));
            }
            lines.join("\n")
        };
        let mut dialog = Popup::confirm(
            item,
            self.project_id(),
            &question,
            subtitle,
            accept,
            PLAY,
            Pick::Submit {
                id: action.id,
                paste: action.paste,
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
fn focus_loss_preserves_panel_draft_picker_and_pending_reply_not_transient_menus() {
    let item = demo_item();
    let mut state = crate::plugins::Panel::default();
    let spec = serde_json::from_value(serde_json::json!({
        "title":"Demo","body":"","actions":[],
        "live":{"controls":[
            {"id":"entry","type":"input","label":"Draft","placeholder":"Value"},
            {"id":"file","type":"path","label":"Archive","directory":false,"extension":"zip"}
        ],"dashboard":{"sections":[{"side":"left","title":"Source","items":["entry","file"]}]}}
    }))
    .unwrap();
    let mut p = Popup::panel(&item, Some(9), spec, "Close").unwrap();
    let mut line = crate::find::Line::default();
    line.insert("unfinished", 1024);
    p.live.editor = Some((0, line));
    state.popup = Some(p);
    state.window_deactivated();
    let p = state.popup.as_mut().unwrap();
    assert_eq!(p.live.editor.as_ref().unwrap().1.query, "unfinished");
    p.live.picking = true;
    state.window_deactivated();
    let p = state.popup.as_mut().unwrap();
    assert!(p.live.picking);
    p.live.picking = false;
    p.pending = true;
    state.window_deactivated();
    assert!(state.popup.as_ref().unwrap().pending);
    assert_eq!(state.surface_epoch, 0);
    let mut consent = Popup::confirm(
        &item,
        Some(9),
        "Confirm",
        "Question".into(),
        "Yes",
        CHECK,
        Pick::Close,
    );
    consent.previous = state.popup.take().map(Box::new);
    state.popup = Some(consent);
    state.window_deactivated();
    assert!(state.popup.as_mut().unwrap().previous.take().is_some());
    assert!(state.window_deactivated());
    assert!(state.popup.is_none());
    assert_eq!(state.surface_epoch, 1);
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
    p.singleton = Some("main".into());
    assert!(p.reuses(&item, Some(9), "main"));
    assert!(!p.reuses(&item, Some(10), "main"));
    assert!(!p.reuses(&item, Some(9), "other"));
    let mut restarted = item.clone();
    restarted.status = Status::Running(24);
    assert!(!p.reuses(&restarted, Some(9), "main"));
    let mut refreshed = make("A");
    refreshed.resume_refresh(p);
    assert!(refreshed.reuses(&item, Some(9), "main"));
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

#[test]
fn approval_labels_are_short_and_cannot_reverse_consent() {
    use crate::model::Language::{Chinese, English};
    assert_eq!(
        approval_action("component.stop", "停止内核", Chinese),
        "停止内核"
    );
    assert_eq!(approval_action("component.stop", "Cancel", English), "Stop");
    assert_eq!(
        approval_action("component.uninstall", "卸载内核 · 保留数据", Chinese),
        "卸载内核"
    );
    assert_eq!(approval_action("other", "取消", Chinese), "确认");
}

#[test]
fn menu_trigger_preserves_confirmations_across_dropdown_switches_and_dismissal() {
    let spec = serde_json::from_value(serde_json::json!({
        "title":"Demo","body":"",
        "actions":[{"id":"stop","label":"Stop","confirm":true},{"id":"refresh","label":"Refresh"},
                   {"id":"revoke","label":"Revoke device","confirm":true}],
        "live":{"controls":[{"id":"source","type":"choice","label":"Source","selected":"one",
            "options":[{"value":"one","label":"One","detail":"owner/repo"}]}],
            "dashboard":{"sections":[
                {"side":"left","title":"Service","items":["source","stop","refresh"],
                 "details":{"menu":["refresh","stop"],"rows":[],"project":false}},
                {"side":"right","title":"Devices","items":["revoke"],
                 "details":{"rows":[{"label":"Phone","value":"Now","action":"revoke","copy":false}],"menu":[],"project":false}}
            ]}}
    })).unwrap();
    let mut p = Popup::panel(&demo_item(), Some(9), spec, "Close").unwrap();
    assert_eq!(p.rows.len(), 4);
    assert!(matches!(p.rows[p.cursor].pick, Pick::Field(_)));
    p.toggle_more(0);
    assert_eq!(p.rows[p.cursor].label, "Refresh");
    assert!(p.navigate_more("up"));
    assert_eq!(p.rows[p.cursor].label, "Stop");
    assert!(p.navigate_more("down"));
    assert_eq!(p.rows[p.cursor].label, "Refresh");
    assert!(p.navigate_more("end"));
    assert_eq!(p.cursor, 2);
    assert!(p.navigate_more("tab"));
    assert_eq!(p.cursor, 0);
    assert!(!p.navigate_more("down"));
    p.toggle_more(0);
    assert!(matches!(&p.rows[2].pick, Pick::MenuItem(a) if a.id == "stop" && a.confirm));
    p.switch_column(true);
    assert_eq!(p.cursor, 4);
    p.toggle_more(p.cursor);
    assert!(matches!(&p.rows[p.cursor].pick, Pick::MenuItem(a) if a.id == "revoke" && a.confirm));
    assert_eq!(p.rows.len(), 5);
    assert!(p.dismiss_dropdown());
    assert_eq!(p.rows.len(), 4);
    assert_eq!(p.cursor, 2);
    p.toggle_more(2);
    p.toggle_more(2);
    assert_eq!(p.rows.len(), 4);
}

#[test]
fn leaving_a_form_field_submits_its_draft_and_then_runs_what_was_clicked() {
    let item = demo_item();
    let make = |addr: &str, devices: [&str; 2]| {
        let rows: Vec<_> = devices
            .iter()
            .enumerate()
            .map(|(i, name)| {
                serde_json::json!({"label":name,"value":"","action":null,"copy":false,
                    "inline":[format!("drop.{i}"), format!("name.{i}")],"status":"online"})
            })
            .collect();
        let spec = serde_json::from_value(serde_json::json!({
            "title":"Demo","body":"",
            "actions":[{"id":"connect","label":"Connect"},
              {"id":"drop.0","label":"Drop"},{"id":"drop.1","label":"Drop"}],
            "live":{"controls":[
                {"id":"addr","type":"input","label":"Host","placeholder":"","value":addr},
                {"id":"password","type":"input","label":"Password","placeholder":"","masked":true},
                {"id":"name.0","type":"input","label":"Name","placeholder":"","value":"x"},
                {"id":"name.1","type":"input","label":"Name","placeholder":"","value":"x"}
              ],
              "dashboard":{"sections":[
                {"side":"left","title":"Remote","items":["addr","password","connect"]},
                {"side":"right","title":"Devices",
                 "items":["drop.0","drop.1","name.0","name.1"],
                 "details":{"rows":rows,"menu":[],"primary":null,"project":false}}
              ]}
            }
        }))
        .unwrap();
        Popup::panel(&item, Some(9), spec, "Close").unwrap()
    };
    let at = |p: &Popup, id: &str| p.rows.iter().position(|r| r.item() == Some(id)).unwrap();
    let edit = |p: &mut Popup, id: &str, text: &str| {
        let mut line = crate::find::Line::default();
        line.insert(text, 1024);
        p.live.editor = Some((at(p, id), line));
    };
    let mut p = make("", ["a", "b"]);
    let (addr, password, connect) = (at(&p, "addr"), at(&p, "password"), at(&p, "connect"));
    edit(&mut p, "addr", " host:1 ");
    let draft = Some(("addr".to_owned(), "host:1".to_owned()));
    assert_eq!(p.unsent_draft(connect), draft);
    assert_eq!(p.unsent_draft(password), draft);
    assert_eq!(p.unsent_draft(addr), None);
    assert_eq!(p.unsent_draft(p.rows.len() - 1), None);
    // 改名提交后立即生效，点别处不能顺带改掉。
    edit(&mut p, "name.0", "other");
    assert_eq!(p.unsent_draft(connect), None);

    // 答复回来后接着执行，正在填写的下一项也保留。
    edit(&mut p, "password", "half");
    p.live.next = Some(connect);
    let mut fresh = make("host:1", ["a", "b"]);
    fresh.resume_refresh(p);
    assert_eq!(fresh.live.next, Some(connect));
    let (index, line) = fresh.live.editor.as_ref().unwrap();
    assert_eq!((*index, line.query.as_str()), (password, "half"));
    edit(&mut fresh, "addr", "host:1");
    assert_eq!(fresh.unsent_draft(connect), None);

    // 刷新后同一序号换成了别的设备，不能执行。
    for (devices, runs) in [(["a", "b"], true), (["b", "a"], false)] {
        let mut old = make("", ["a", "b"]);
        let drop = at(&old, "drop.0");
        old.live.next = Some(drop);
        let mut fresh = make("", devices);
        fresh.resume_refresh(old);
        assert_eq!(fresh.live.next, runs.then_some(drop));
    }
}
