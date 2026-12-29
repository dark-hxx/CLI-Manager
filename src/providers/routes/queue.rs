use super::*;
use crate::provider::relay::{self, Mode, Queue};
use crate::providers::details::card;

impl Workspace {
    pub(in crate::providers) fn relay_rank(&self, item: &Provider) -> Option<usize> {
        self.prefs
            .relay(item.tool)
            .ids
            .iter()
            .position(|id| *id == item.id)
            .map(|i| i + 1)
    }

    fn update_queue(
        &mut self,
        tool: Tool,
        change: impl FnOnce(&mut Queue),
        cx: &mut Context<Self>,
    ) {
        if !self.in_catalog()
            || self.catalog.surface != Surface::Routes
            || self.provider_tool != tool
            || !self.provider_writable(cx)
        {
            return;
        }
        let mut next = self.prefs.relay(tool).clone();
        let old = next.mode;
        change(&mut next);
        if &next == self.prefs.relay(tool) {
            return;
        }
        self.catalog.relay_review = None;
        let mode = next.mode;
        if old != Mode::Off && mode != Mode::Off || !self.prefs.set_relay(tool, next) {
            self.show(
                self.t(
                    "队列已变化，请核对供应商和密钥后重试",
                    "Check the queue, providers and keys before retrying.",
                ),
                cx,
            );
            return;
        }
        let message = if old == mode {
            self.t("已保存队列，中转未开启", "Queue saved. Relay is off.")
        } else {
            self.t("已保存，仅影响后续会话", "Saved for new sessions only")
        };
        self.save_provider_change(message.into(), cx);
    }

    pub(super) fn queue_control(&self, item: &Provider, p: Theme, cx: &Context<Self>) -> Div {
        let id = item.id;
        let tool = item.tool;
        let q = self.prefs.relay(tool);
        if let Some(rank) = self.relay_rank(item) {
            return p.badge(format!("#{rank}"));
        }
        let blocked = if self.catalog.relay_review.is_some_and(|(t, _)| t == tool) {
            Some(self.t("请先取消启用确认", "Cancel the pending review first"))
        } else if q.mode != Mode::Off {
            Some(self.t("关闭中转后可编辑队列", "Turn off the relay to edit"))
        } else if q.ids.len() >= 8 {
            Some(self.t("最多 8 个供应商", "Up to 8 providers"))
        } else {
            None
        };
        row().child(
            p.icon_button(("enqueue", id), ADD)
                .tooltip(p.tip(blocked.unwrap_or(self.t("加入路由队列", "Add to routing queue"))))
                .when(blocked.is_some(), |el| {
                    el.opacity(0.4).cursor(gpui::CursorStyle::Arrow)
                })
                .when(blocked.is_none(), |el| {
                    el.on_click(cx.listener(move |ui, _, _, cx| {
                        ui.update_queue(tool, |q| q.ids.push(id), cx)
                    }))
                }),
        )
    }

    fn queue_row(
        &self,
        index: usize,
        id: u64,
        editable: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let tool = self.provider_tool;
        let provider = self
            .prefs
            .providers
            .iter()
            .find(|item| item.id == id && item.tool == tool);
        let name = provider.map_or(self.t("供应商不可用", "Unavailable"), |item| {
            &item.name
        });
        let url = provider
            .and_then(|item| item.managed.as_ref())
            .map_or_else(String::new, |m| m.base_url.clone());
        let move_button = |up: bool| {
            let (key, glyph, hint) = if up {
                ("queue-up", "ArrowUp", self.t("上移", "Move up"))
            } else {
                ("queue-down", "ArrowDown", self.t("下移", "Move down"))
            };
            let disabled = if up {
                index == 0
            } else {
                index + 1 >= self.prefs.relay(tool).ids.len()
            };
            p.icon_button((key, id), glyph)
                .tooltip(p.tip(hint))
                .when(disabled, |el| {
                    el.opacity(0.3).cursor(gpui::CursorStyle::Arrow)
                })
                .when(!disabled, |el| {
                    el.on_click(cx.listener(move |ui, _, _, cx| {
                        ui.update_queue(
                            tool,
                            |q| {
                                if q.ids.get(index) == Some(&id) {
                                    let other = if up {
                                        index.saturating_sub(1)
                                    } else {
                                        index + 1
                                    };
                                    if other < q.ids.len() {
                                        q.ids.swap(index, other);
                                    }
                                }
                            },
                            cx,
                        )
                    }))
                })
        };
        row()
            .gap(px(8.))
            .py(px(5.))
            .flex_none()
            .child(
                p.badge(format!("#{}", index + 1))
                    .text_color(rgb(if index == 0 { p.accent } else { p.sub })),
            )
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                text(name, 13., p.text)
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .when(index == 0, |el| {
                                el.child(text(self.t("首选", "Primary"), 12., p.accent))
                            }),
                    )
                    .child(
                        text(
                            &url,
                            12.,
                            if url.to_ascii_lowercase().starts_with("http://") {
                                p.red
                            } else {
                                p.sub
                            },
                        )
                        .id(("queue-url", id))
                        .truncate()
                        .tooltip(p.tip(url)),
                    ),
            )
            .when(editable, |el| {
                el.child(move_button(true)).child(move_button(false)).child(
                    p.icon_button(("dequeue", id), CROSS)
                        .tooltip(p.tip(self.t("移出队列", "Remove from queue")))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.update_queue(tool, |q| q.ids.retain(|value| *value != id), cx)
                        })),
                )
            })
    }

    fn queue_parameters(&self, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.provider_tool;
        let q = self.prefs.relay(tool);
        let values = [
            (
                self.t("最大重试次数", "Max retries"),
                q.retries as u16,
                1,
                5,
                1,
            ),
            (
                self.t("连续失败熔断阈值", "Failures before cooldown"),
                q.failures as u16,
                1,
                10,
                1,
            ),
            (
                self.t("熔断冷却（秒）", "Cooldown (seconds)"),
                q.cooldown,
                10,
                300,
                10,
            ),
        ];
        let rows = values
            .into_iter()
            .enumerate()
            .map(|(i, (label, value, min, max, step))| {
                let button = |inc: bool| {
                    let (key, glyph, hint) = if inc {
                        ("queue-inc", ADD, self.t("增加", "Increase"))
                    } else {
                        ("queue-dec", MINUS, self.t("减少", "Decrease"))
                    };
                    let disabled =
                        q.mode != Mode::Off || if inc { value >= max } else { value <= min };
                    p.icon_button((key, i), glyph)
                        .tooltip(p.tip(hint))
                        .when(disabled, |el| {
                            el.opacity(0.3).cursor(gpui::CursorStyle::Arrow)
                        })
                        .when(!disabled, |el| {
                            el.on_click(cx.listener(move |ui, _, _, cx| {
                                let next = if inc {
                                    value + step
                                } else {
                                    value.saturating_sub(step)
                                };
                                ui.update_queue(
                                    tool,
                                    |queue| match i {
                                        0 => queue.retries = next as u8,
                                        1 => queue.failures = next as u8,
                                        _ => queue.cooldown = next,
                                    },
                                    cx,
                                )
                            }))
                        })
                };
                row()
                    .gap(px(4.))
                    .child(text(label, 13., p.sub).flex_1())
                    .child(button(false))
                    .child(
                        text(value.to_string(), 13., p.text)
                            .w(px(38.))
                            .text_center(),
                    )
                    .child(button(true))
            });
        let description = self.t(
            "连接失败或收到 401、403、408、429、5xx 时按序尝试，每家最多一次。开始输出后不再切换。",
            "On connection failure or HTTP 401, 403, 408, 429 or 5xx, try each provider once in order. No retry after output starts."
        );
        col()
            .gap(px(4.))
            .children(rows)
            .child(text(description, 12., p.muted).line_height(px(18.)))
    }

    fn queue_consent(&self, mode: Mode, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.provider_tool;
        let revision = self.workspace_revision();
        let queue = self.prefs.relay(tool);
        let count = if mode == Mode::Manual {
            1
        } else {
            queue.ids.len()
        };
        let http = self.prefs.providers.iter().any(|item| {
            queue.ids.iter().take(count).any(|id| *id == item.id)
                && item
                    .managed
                    .as_ref()
                    .is_some_and(|m| m.base_url.to_ascii_lowercase().starts_with("http://"))
        });
        let msg = if mode == Mode::Auto {
            self.t("启用自动故障转移？新会话和续聊的对话内容可能发送到以上所有地址，可能产生额外费用。",
                "Enable automatic failover? New and resumed conversations may be sent to every address above and incur additional charges.")
        } else {
            self.t("启用手动中转？新会话和续聊的对话内容只转发给以上首选地址。",
                "Enable manual relay? New and resumed conversations are forwarded only to the primary address above.")
        };
        col()
            .gap(px(8.))
            .rounded_md()
            .p(px(12.))
            .bg(rgb(p.panel))
            .child(text(msg, 13., p.text).line_height(px(19.)))
            .when(http, |el| {
                el.child(
                    text(
                        self.t(
                            "HTTP 地址将明文传输密钥和内容，请先核对地址。",
                            "HTTP sends keys and content in plain text. Verify the destinations.",
                        ),
                        12.,
                        p.red,
                    )
                    .line_height(px(18.)),
                )
            })
            .child(
                row()
                    .justify_end()
                    .gap(px(8.))
                    .child(p.button("queue-cancel", self.t("取消", "Cancel")).on_click(
                        cx.listener(|ui, _, _, cx| {
                            ui.catalog.relay_review = None;
                            cx.notify();
                        }),
                    ))
                    .child(
                        p.primary("queue-approve")
                            .child(self.t("确认启用", "Enable relay"))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if ui.catalog.relay_review == Some((tool, mode))
                                    && ui.workspace_revision() == revision
                                {
                                    ui.update_queue(tool, |q| q.mode = mode, cx)
                                } else {
                                    ui.catalog.relay_review = None;
                                    ui.show(
                                        ui.t(
                                            "设置已变化，请重新确认",
                                            "Settings changed. Review again.",
                                        ),
                                        cx,
                                    );
                                }
                            })),
                    ),
            )
    }

    pub(super) fn relay_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.provider_tool;
        let queue = self.prefs.relay(tool);
        let off = queue.mode == Mode::Off;
        let review = self
            .catalog
            .relay_review
            .filter(|(t, _)| *t == tool && off)
            .map(|(_, mode)| mode);
        let editable = off && review.is_none();
        let auto = queue.mode == Mode::Auto;
        let modes = [
            (Mode::Off, self.t("关闭", "Off")),
            (Mode::Manual, self.t("手动中转", "Manual")),
            (Mode::Auto, self.t("自动故障转移", "Failover")),
        ];
        let controls =
            p.segmented()
                .children(modes.into_iter().enumerate().map(|(index, (mode, label))| {
                    p.segment(("relay-mode", index), label, mode == queue.mode)
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if mode == Mode::Off {
                                ui.catalog.relay_review = None;
                                ui.update_queue(tool, |q| q.mode = Mode::Off, cx);
                                cx.notify();
                                return;
                            }
                            let current = ui.prefs.relay(tool);
                            if current.mode == mode {
                                return;
                            }
                            if current.mode != Mode::Off {
                                ui.show(
                                    ui.t(
                                        "请先关闭中转再切换模式",
                                        "Turn off the relay before changing modes.",
                                    ),
                                    cx,
                                );
                            } else if current.ids.is_empty()
                                || mode == Mode::Auto && current.ids.len() < 2
                            {
                                ui.show(
                                    ui.t(
                                        "请先添加供应商，自动模式至少需要两家",
                                        "Add providers first. Failover needs at least two.",
                                    ),
                                    cx,
                                );
                            } else if ui.provider_writable(cx) {
                                ui.catalog.relay_review = Some((tool, mode));
                                cx.notify();
                            }
                        }))
                }));
        let changed = !off && !self.prefs.relay_approved(tool);
        let help = if changed {
            self.t("中转目标地址已变化，新会话将被拦截。请关闭中转并重新确认。","Destinations changed. New relay launches are blocked until you turn off and confirm again.")
        } else if review.is_some() {
            self.t(
                "尚未启用，请核对以下地址并在列表末尾确认。",
                "Not enabled yet. Verify the destinations and confirm below.",
            )
        } else if queue.ids.is_empty() {
            self.t("在下方列表点 + 添加已就绪的托管供应商。第一家为首选，自动模式按队列顺序切换。","Click + below to queue ready managed providers. The first is primary; backups are tried in order.")
        } else {
            self.t("仅作用于绑定或默认使用首选供应商的本机新会话和续聊。已有会话、WSL 和 SSH 不变。",
                "For new local launches and resumes using the primary via a project or workspace default. Existing sessions, WSL and SSH are unchanged.")
        };
        let show_parameters = review != Some(Mode::Manual) && (off || auto);
        let n = if queue.mode == Mode::Manual || review == Some(Mode::Manual) {
            1
        } else {
            queue.ids.len()
        };
        card(p)
            .gap(px(9.))
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(TRANSFER, 16., p.accent))
                    .child(
                        text(self.t("路由队列", "Routing queue"), 15., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(div().flex_1())
                    .child(controls),
            )
            .child(text(help, 12., if changed { p.red } else { p.sub }).line_height(px(18.)))
            .when(!queue.ids.is_empty(), |el| {
                el.child(
                    col().children(
                        queue
                            .ids
                            .iter()
                            .take(n)
                            .enumerate()
                            .map(|(i, id)| self.queue_row(i, *id, editable, p, cx)),
                    ),
                )
            })
            .when(!off, |el| {
                el.child(text(
                    self.t(
                        "关闭中转后可编辑队列和参数。",
                        "Turn off the relay to edit the queue and settings.",
                    ),
                    12.,
                    p.muted,
                ))
            })
            .when_some(review, |el, mode| el.child(self.queue_consent(mode, p, cx)))
            .when(
                show_parameters && !queue.ids.is_empty() && review.is_none(),
                |el| {
                    el.child(
                        row().child(
                            p.button("relay-tuning", self.t("故障转移参数", "Failover settings"))
                                .child(icon(
                                    if self.catalog.relay_tuning {
                                        DOWN
                                    } else {
                                        CHEVRON
                                    },
                                    13.,
                                    p.sub,
                                ))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.catalog.relay_tuning = !ui.catalog.relay_tuning;
                                    cx.notify();
                                })),
                        ),
                    )
                    .when(self.catalog.relay_tuning, |el| {
                        el.child(self.queue_parameters(p, cx))
                    })
                },
            )
            .child(self.live_relays(p, cx))
    }

    fn live_relays(&self, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.provider_tool;
        let live = relay::live(tool);
        let name = |id: u64| {
            self.prefs
                .providers
                .iter()
                .find(|item| item.id == id)
                .map_or_else(|| format!("#{id}"), |item| item.name.clone())
        };
        col()
            .gap(px(4.))
            .child(
                row()
                    .gap(px(6.))
                    .child(dot(if live.is_empty() { p.muted } else { p.green }))
                    .child(text(
                        format!(
                            "{} · {}",
                            self.t("运行中的中转", "Active relays"),
                            live.len()
                        ),
                        12.,
                        p.sub,
                    ))
                    .child(
                        p.icon_button("relay-refresh", REFRESH)
                            .tooltip(p.tip(self.t("刷新运行状态", "Refresh relay status")))
                            .on_click(cx.listener(|_, _, _, cx| cx.notify())),
                    ),
            )
            .children(live.into_iter().map(|state| {
                let current = state
                    .current
                    .map(name)
                    .unwrap_or_else(|| self.t("等待请求", "Waiting").to_owned());
                let status = state
                    .last_status
                    .map_or(String::new(), |code| format!(" · HTTP {code}"));
                let info = format!(
                    "{} → {current} · {} {} · {} {}{status}",
                    name(state.primary),
                    self.t("尝试", "Attempts"),
                    state.attempts,
                    self.t("失败", "Failures"),
                    state.failures
                );
                let cooling = state
                    .cooling
                    .into_iter()
                    .map(name)
                    .collect::<Vec<_>>()
                    .join(", ");
                col()
                    .child(text(info, 12., p.sub).line_height(px(18.)))
                    .when(!cooling.is_empty(), |el| {
                        el.child(text(
                            format!("{}: {cooling}", self.t("熔断中", "Cooling down")),
                            12.,
                            p.red,
                        ))
                    })
            }))
    }
}
