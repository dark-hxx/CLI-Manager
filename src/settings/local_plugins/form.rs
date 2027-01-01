use super::*;
use crate::plugins::{AGENT_ACTIVITY, PROJECTS_WRITE, Setting};
use serde_json::Value;

impl Workspace {
    pub(super) fn plugin_form(
        &self,
        item: &Item,
        editable: bool,
        width: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let m = &item.manifest;
        let mut form = col().gap(px(10.)).min_w_0().flex_none();
        if m.shares_activity() {
            let owner = m.id.clone();
            let shared = item.values.get(AGENT_ACTIVITY).and_then(Value::as_bool) == Some(true);
            form = form.child(
                row()
                    .gap(px(8.))
                    .p(px(9.))
                    .rounded(px(8.))
                    .bg(rgb(mix(p.panel, p.accent, 6)))
                    .child(icon("ShieldAlert", 15., p.accent))
                    .child(
                        text(
                            if m.requests(crate::plugins::events::AGENT) {
                                self.t(
                                    "分享智能体状态及后续 Hook 事件类型（不含内容）",
                                    "Share agent status and future Hook event types (no content)",
                                )
                            } else {
                                self.t(
                                    "分享智能体状态（不含终端内容）",
                                    "Share agent status (no terminal content)",
                                )
                            },
                            13.,
                            p.text,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(control(
                        self.switch_view(format!("plugin-permission-{owner}"), shared, p),
                        editable,
                        cx,
                        move |ui, cx| {
                            ui.plugin_action(
                                Action::Configure(owner.clone(), AGENT_ACTIVITY.into(), !shared),
                                cx,
                            )
                        },
                    )),
            );
        }
        if m.writes_projects() {
            let owner = m.id.clone();
            let granted = item.values.get(PROJECTS_WRITE).and_then(Value::as_bool) == Some(true);
            form = form.child(
                row()
                    .gap(px(8.))
                    .p(px(9.))
                    .rounded(px(8.))
                    .bg(rgb(mix(p.panel, p.accent, 6)))
                    .child(icon("ShieldAlert", 15., p.accent))
                    .child(
                        col()
                            .gap(px(2.))
                            .flex_1()
                            .min_w_0()
                            .child(text(
                                self.t("允许远程编辑项目", "Allow remote project editing"),
                                13.,
                                p.text,
                            ))
                            .child(text(
                                self.t(
                                    "可控制本机的设备能新建、修改和移除项目与目录，不删除磁盘文件",
                                    "Devices with control can add, change and remove projects and folders. Files on disk are kept.",
                                ),
                                12.,
                                p.sub,
                            )),
                    )
                    .child(control(
                        self.switch_view(format!("plugin-projects-write-{owner}"), granted, p),
                        editable,
                        cx,
                        move |ui, cx| {
                            ui.plugin_action(
                                Action::Configure(owner.clone(), PROJECTS_WRITE.into(), !granted),
                                cx,
                            )
                        },
                    )),
            );
        }
        let settings: Vec<_> = m
            .contributes
            .settings
            .iter()
            .filter(|s| s.key != AGENT_ACTIVITY)
            .collect();
        if settings.is_empty() {
            return form;
        }
        let changed = settings
            .iter()
            .any(|s| item.values.get(&s.key).is_some_and(|v| v != &s.default));
        let owner = m.id.clone();
        form = form.child(
            row()
                .justify_between()
                .gap(px(8.))
                .flex_wrap()
                .child(
                    text(self.t("插件设置", "Plugin settings"), 13., p.text)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(control(
                    p.button(format!("plugin-reset-{owner}"), "")
                        .child(icon("RotateCcw", 13., p.sub))
                        .child(self.t("恢复默认", "Reset defaults"))
                        .tooltip(p.tip(self.t(
                            "仅重置插件设置，不更改授权",
                            "Reset settings without changing permissions",
                        ))),
                    editable && changed,
                    cx,
                    move |ui, cx| ui.plugin_action(Action::ResetFields(owner.clone()), cx),
                )),
        );
        let mut seen = std::collections::HashSet::new();
        for first in &settings {
            if !seen.insert(&first.group) {
                continue;
            }
            if !first.group.is_empty() {
                let group = m.localized(
                    self.lang(),
                    &format!("settingGroup.{}", first.key),
                    &first.group,
                );
                form = form.child(text(group, 12., p.accent).font_weight(FontWeight::SEMIBOLD));
            }
            for field in settings.iter().filter(|f| f.group == first.group) {
                let title =
                    m.localized(self.lang(), &format!("setting.{}", field.key), &field.title);
                let labels = col()
                    .min_w_0()
                    .gap(px(3.))
                    .when(width >= 510., |d| d.flex_1())
                    .child(text(title, 13., p.text))
                    .when(!field.description.is_empty(), |d| {
                        let description = m.localized(
                            self.lang(),
                            &format!("settingDesc.{}", field.key),
                            &field.description,
                        );
                        d.child(text(description, 12., p.sub))
                    });
                form = form.child(
                    row()
                        .flex_none()
                        .min_w_0()
                        .gap(px(8.))
                        .justify_between()
                        .when(width < 510., |d| d.flex_col().items_start())
                        .child(labels)
                        .child(self.plugin_field(item, field, editable, p, cx)),
                );
            }
        }
        form
    }

    fn plugin_field(
        &self,
        item: &Item,
        field: &Setting,
        editable: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let m = &item.manifest;
        let id = m.id.clone();
        let key = field.key.clone();
        let uid = format!("plugin-setting-{id}-{key}");
        let value = item.values.get(&key).unwrap_or(&field.default);
        let container = row().gap(px(5.)).flex_none();
        if let Some(on) = value.as_bool() {
            return container.child(control(
                self.switch_view(uid, on, p),
                editable,
                cx,
                move |ui, cx| {
                    ui.plugin_action(Action::SetField(id.clone(), key.clone(), (!on).into()), cx)
                },
            ));
        }
        if let Some(selected) = value.as_str() {
            let choices: Vec<_> = field
                .options
                .iter()
                .map(|o| {
                    let title =
                        m.localized(self.lang(), &format!("option.{key}.{}", o.value), &o.title);
                    (o.value.clone(), title.to_owned())
                })
                .collect();
            let current = choices
                .iter()
                .find(|(v, _)| v == selected)
                .map_or_else(|| selected.to_owned(), |(_, label)| label.clone());
            let selected = selected.to_owned();
            let button = p
                .button(uid, "")
                .w(px(166.))
                .justify_between()
                .child(text(&current, 12., p.text).flex_1().min_w_0().truncate())
                .child(icon(DOWN, 14., p.sub))
                .tooltip(p.tip(current));
            return container.child(if editable {
                button.on_click(cx.listener(move |ui, event: &gpui::ClickEvent, _, cx| {
                    ui.plugin_choices(&id, &key, choices.clone(), &selected, event.position(), cx);
                }))
            } else {
                button.opacity(0.45).cursor_default()
            });
        }
        if let (Some(n), Some((min, max, step))) = (value.as_i64(), field.range()) {
            let button = |plus: bool| {
                let next = if plus {
                    n + i64::from(step)
                } else {
                    n - i64::from(step)
                };
                let action = Action::SetField(id.clone(), key.clone(), next.into());
                let name = if plus {
                    self.t("增加", "Increase")
                } else {
                    self.t("减少", "Decrease")
                };
                control(
                    p.icon_button(format!("{uid}-{plus}"), if plus { ADD } else { MINUS })
                        .tooltip(p.tip(format!("{name} {step}"))),
                    editable && (i64::from(min)..=i64::from(max)).contains(&next),
                    cx,
                    move |ui, cx| ui.plugin_action(action.clone(), cx),
                )
            };
            return container
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(p.line))
                .child(button(false))
                .child(
                    text(n.to_string(), 13., p.text)
                        .min_w(px(65.))
                        .text_center()
                        .id(uid.clone())
                        .tooltip(p.tip(format!("{min} – {max}"))),
                )
                .child(button(true));
        }
        container.child(text(self.t("无效设置", "Invalid setting"), 12., p.red))
    }
}
