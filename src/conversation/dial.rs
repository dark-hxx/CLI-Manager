//! 输入框右下角的模型与思考强度：模型点开是清单，强度点开是可以拖的滑杆。
//! 滑杆是一排小方块，拖到哪里亮到哪里，松手就换；点一下、用方向键停在某一档也一样。
//! 做法与 Red Code 的 `effort.rs`、Tap Code 的选项面板相同。
use super::{View, pet::accent};
use crate::{
    cli::{
        models::{self, Model, ladder, model_label},
        screen::{Engine, Menu},
    },
    model::Language,
    settings::mix,
    style::*,
    workspace::Workspace,
};
use gpui::{
    AnyElement, Bounds, Context, Div, Entity, FontWeight, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Stateful, Window, canvas, div, fill, point, prelude::*,
    px, quad, rgb, size,
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

/// 把手滑到新位置要多久。
const GLIDE: Duration = Duration::from_millis(150);
/// 方向键停下多久就换。连按几下只发一次命令。
const PAUSE: Duration = Duration::from_millis(600);
/// 等 Codex 的状态行写出新值，最多等这么久，单位毫秒。换到 Max、Ultra 时它先播约两秒动画。
const SETTLE: u32 = 8000;
const TRACK: f32 = 28.;
const THUMB: f32 = 18.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Panel {
    Models,
    Effort,
}

/// 刚切换、记录或状态行还没跟上时先显示的值。
struct Switched {
    model: Option<String>,
    effort: Option<String>,
    at: i64,
}

#[derive(Clone, Copy)]
struct Glide {
    from: f32,
    to: f32,
    since: Instant,
}

#[derive(Default)]
pub(super) struct Dial {
    pub(super) open: Option<Panel>,
    /// 滑杆上挑到的一档，还没有换。
    draft: Option<String>,
    dragging: bool,
    /// 按过几次方向键，用来认出最后一次。
    nudges: u32,
    glide: Rc<Cell<Option<Glide>>>,
    models: Arc<[Model]>,
    switched: Option<Switched>,
}

impl Dial {
    pub(super) fn close(&mut self) {
        self.open = None;
        self.draft = None;
        self.dragging = false;
    }

    /// 状态行已经写出刚选的值，之后以它为准。
    pub(super) fn caught_up(&mut self, shown: &Engine) {
        let effort = shown.effort.as_deref().unwrap_or_default();
        if self.switched.as_ref().is_some_and(|switched| {
            let model = switched.model.as_deref();
            let wanted = switched.effort.as_deref();
            model.is_none_or(|model| models::same(model, &shown.model))
                && wanted.is_none_or(|wanted| wanted.eq_ignore_ascii_case(effort))
        }) {
            self.switched = None;
        }
    }

    /// 把手这一刻在哪里（0–1），以及是不是还在动。拖着走时紧跟指针。
    fn at(glide: &Cell<Option<Glide>>, to: f32, still: bool, now: Instant) -> (f32, bool) {
        let seen = |g: Glide| {
            let t = now.duration_since(g.since).as_secs_f32() / GLIDE.as_secs_f32();
            let eased = 1. - (1. - t.min(1.)).powi(3);
            (g.from + (g.to - g.from) * eased, t < 1.)
        };
        let next = match glide.get() {
            Some(g) if !still && g.to == to => g,
            Some(g) if !still => Glide {
                from: seen(g).0,
                to,
                since: now,
            },
            _ => Glide {
                from: to,
                to,
                since: now,
            },
        };
        glide.set(Some(next));
        if next.from == next.to {
            return (to, false);
        }
        seen(next)
    }
}

/// 横坐标落在第几档：最近的那一档，超出两端的算到两端。
fn step(x: f32, left: f32, width: f32, count: usize) -> usize {
    let last = count.saturating_sub(1) as f32;
    (((x - left) / width.max(1.)).clamp(0., 1.) * last).round() as usize
}

/// 画一排方块与把手。颜色由淡灰渐变到 CLI 的颜色。`at` 为空时不在任何一档，只画底色。
fn squares(bounds: Bounds<Pixels>, at: Option<f32>, ink: u32, p: Theme, window: &mut Window) {
    // 对齐到实际像素，任何缩放比例下方块都一样大、边缘清楚。
    let scale = window.scale_factor();
    let snap = |v: f32| (v * scale).round() / scale;
    let (cell, side) = (snap(6.), snap(4.3));
    let (left, top) = (
        snap(f32::from(bounds.left()) + 2.),
        snap(f32::from(bounds.top()) + 5.),
    );
    let right = f32::from(bounds.right()) - 2.;
    let bottom = f32::from(bounds.bottom()) - 5.;
    let width = (right - left).max(1.);
    let lit = left + width * at.unwrap_or(-1.);
    let base = mix(p.panel, p.text, 12);
    let shade = |t: f32| {
        let (from, middle) = (mix(p.panel, p.text, 16), mix(p.panel, ink, 55));
        let part = |t: f32| (t.clamp(0., 1.) * 100.) as u32;
        if t < 0.45 {
            mix(from, middle, part(t / 0.45))
        } else {
            mix(middle, ink, part((t - 0.45) / 0.55))
        }
    };
    let square = |x: f32, y: f32, w: f32| {
        Bounds::new(point(px(x), px(y)), size(px(w), px(side.min(bottom - y))))
    };
    let mut x = left;
    while x + side <= right + 0.5 {
        let on = (lit - x).clamp(0., side);
        let color = shade((x - left) / width);
        let mut y = top;
        while y < bottom - 0.5 {
            if on < side {
                window.paint_quad(fill(square(x, y, side), rgb(base)));
            }
            if on > 0. {
                window.paint_quad(fill(square(x, y, on), rgb(color)));
            }
            y += cell;
        }
        x += cell;
    }
    let Some(at) = at else { return };
    let thumb = Bounds::new(
        point(
            bounds.left() + (bounds.size.width - px(THUMB)) * at,
            bounds.top(),
        ),
        size(px(THUMB), bounds.size.height),
    );
    let halo = thumb.dilate(px(2.5));
    window.paint_quad(fill(halo, rgb(mix(p.panel, ink, 24))).corner_radii(px(8.5)));
    window.paint_quad(quad(
        thumb,
        px(6.),
        rgb(mix(0xffffff, ink, 14)),
        px(1.5),
        rgb(ink),
        gpui::BorderStyle::Solid,
    ));
}

/// 一条滑杆：由弱到强的几档、停在哪里、名称下面写什么。
pub(super) struct Slider {
    levels: Vec<String>,
    at: usize,
    now: Option<usize>,
    /// 现在用的不分强弱，不在滑杆上：它的名称。
    off: Option<String>,
}

impl Workspace {
    /// 当前模型与思考强度。Codex 与 Antigravity 一直显示在输入行下方，切换后立即更新；
    /// Claude Code 只在启动画面写明，之后以记录为准。
    pub(super) fn chat_engine(&self, id: u64, view: &View) -> Option<Engine> {
        let logged = view.snapshot.as_ref().and_then(|snapshot| {
            Some(Engine {
                model: model_label(snapshot.model.as_deref()?),
                effort: snapshot.effort.clone(),
            })
        });
        let shown = view.screen.engine.clone();
        let live = self.chat_cli(id)?.live();
        let mut engine = if live {
            shown.or(logged)
        } else {
            let level = shown.as_ref().and_then(|shown| shown.effort.clone());
            logged
                .map(|logged| Engine {
                    effort: logged.effort.or(level),
                    ..logged
                })
                .or(shown)
        }?;
        if let Some(switched) = &view.dial.switched {
            let snapshot = view.snapshot.as_ref();
            // 换过之后新的一轮已有回复，或 CLI 自己说了换成什么，都比刚选的那个准。
            // 工作途中换的，这一轮剩下的回复仍写着原来的，不算。
            let settled = if live {
                super::now() - switched.at >= i64::from(SETTLE)
            } else {
                snapshot.is_some_and(|s| s.answered_since(switched.at))
            };
            let told = snapshot.map(|s| s.set).unwrap_or_default();
            let ours = |told: Option<i64>| !settled && told.is_none_or(|at| at < switched.at);
            if let Some(model) = switched.model.as_ref().filter(|_| ours(told.model)) {
                engine.model.clone_from(model);
            }
            if switched.effort.is_some() && ours(told.effort) {
                engine.effort.clone_from(&switched.effort);
            }
        }
        Some(engine)
    }

    /// 模型与小写的强度，读不到的为空。刚选的强度即使不知道模型也算数。
    fn chat_using(&self, id: u64, view: &View) -> (Option<Engine>, Option<String>) {
        let engine = self.chat_engine(id, view);
        let chosen = view.dial.switched.as_ref();
        let effort = match &engine {
            Some(engine) => engine.effort.as_ref(),
            None => chosen.and_then(|switched| switched.effort.as_ref()),
        };
        let effort = effort.map(|s| s.to_ascii_lowercase());
        (engine, effort)
    }

    fn chat_levels_of(&self, id: u64, view: &View) -> Option<Slider> {
        let basic = self.chat_cli(id)?.levels();
        let (engine, now) = self.chat_using(id, view);
        let model = engine.and_then(|e| models::current(&view.dial.models, &e.model));
        let levels = models::efforts(basic, model, now.as_deref());
        let place = |level: &str| levels.iter().position(|l| l == level);
        let at = now.as_deref().and_then(place);
        let draft = view.dial.draft.as_deref().and_then(place);
        let unknown = || self.t("当前强度未知", "Unknown").to_owned();
        let off = (at.is_none() && draft.is_none())
            .then(|| now.map_or_else(unknown, |level| models::title(&level)));
        Some(Slider {
            at: draft.or(at).unwrap_or(levels.len() / 2),
            now: at,
            off,
            levels,
        })
    }

    /// 点开模型或强度。Antigravity 的模型与强度在它自己的面板里一起选。
    fn chat_dial(&mut self, id: u64, panel: Panel, cx: &mut Context<Self>) {
        let Some(cli) = self.chat_cli(id) else { return };
        let remote = self.tab(id).and_then(|t| t.remote.clone());
        let host_arc = remote.as_ref().and_then(|_| self.plugins.shared_host());
        let root = if remote.is_some() {
            None
        } else {
            self.agent_root(id, cli.tool())
        };
        let aliases = cli.aliases(self.lang() == Language::Chinese);
        if cli.panel() {
            self.chat_model(id, cx);
            return;
        }
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        if view.dial.open == Some(panel) {
            view.dial.close();
            cx.notify();
            return;
        }
        view.adding = false;
        view.dial.draft = None;
        view.dial.glide.set(None);
        if let Some(aliases) = aliases {
            view.dial.models = aliases.into();
            view.dial.open = Some(panel);
            cx.notify();
            return;
        }
        if panel == Panel::Effort {
            view.dial.open = Some(panel);
        }
        cx.notify();
        let load = cx.background_spawn(async move {
            if let (Some(meta), Some(host_arc)) = (remote, host_arc) {
                let raw = host_arc
                    .lock()
                    .ok()
                    .and_then(|h| h.plugin_bridge(&meta.plugin_id).cloned())
                    .and_then(|bridge| {
                        bridge
                            .call(
                                "telemetry.read_model_catalog",
                                serde_json::json!({
                                    "hostId": meta.host_id,
                                    "tool": meta.tool_name,
                                }),
                                Duration::from_secs(10),
                            )
                            .ok()
                    })
                    .and_then(|v| v["rawJson"].as_str().map(str::to_owned));
                return raw
                    .map(|r| crate::cli::parse_models_json(&r))
                    .unwrap_or_default();
            }
            root.and_then(|root| Some(cli.models(root.parent()?)))
                .unwrap_or_default()
        });
        cx.spawn(async move |this, cx| {
            let models = load.await;
            let _ = this.update(cx, |ui, cx| {
                let empty = models.is_empty();
                if let Some(view) = ui.chat_mut(id) {
                    view.dial.models = models.into();
                    if panel == Panel::Models && !empty {
                        view.dial.open = Some(panel);
                    }
                }
                if panel == Panel::Models && empty {
                    // 本机没有清单：用 CLI 自己的选择菜单，它会显示成卡片。
                    ui.chat_model(id, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn chat_draft(&mut self, id: u64, level: Option<&String>, cx: &mut Context<Self>) {
        if let Some(view) = self.chat_mut(id)
            && let Some(level) = level
            && view.dial.draft.as_ref() != Some(level)
        {
            view.dial.draft = Some(level.clone());
            cx.notify();
        }
    }

    /// 设置命令要等 CLI 能收时才发。返回是否已交给它。
    pub(super) fn chat_setting_command(
        &mut self,
        id: u64,
        text: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(view), Some(cli)) = (self.chat(id), self.chat_cli(id)) else {
            return false;
        };
        if view.screen.is_confirming() {
            self.show(
                self.t("请先确认上面的提示", "Confirm the prompt above first"),
                cx,
            );
            return false;
        }
        if view.screen.is_asking() {
            self.show(
                self.t("请先回答上面的问题", "Answer the question above first"),
                cx,
            );
            return false;
        }
        if view.booting || view.sending || (view.working && !cli.switches_midway()) {
            self.show(
                if view.booting {
                    self.t("等 CLI 准备好后才能切换", "Switch once the CLI is ready")
                } else {
                    self.t("本轮结束后才能切换", "Switch after this turn ends")
                },
                cx,
            );
            return false;
        }
        if !self.chat_open(id, cx) {
            return false;
        }
        self.chat_send(id, text, cx);
        true
    }

    fn chat_switch_model(&mut self, id: u64, index: usize, cx: &mut Context<Self>) {
        let Some(view) = self.chat(id) else { return };
        let Some(model) = view.dial.models.get(index).cloned() else {
            return;
        };
        let Some(cli) = self.chat_cli(id) else { return };
        if self.chat_setting_command(id, cli.switch_model(&model.id), cx) {
            self.chat_switched(id, Some(model.name), None, cx);
        }
        cx.notify();
    }

    /// 命令已发出：收起面板，先显示新的值。
    fn chat_switched(
        &mut self,
        id: u64,
        model: Option<String>,
        effort: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let live = self.chat_cli(id).is_some_and(|cli| cli.live());
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        view.dial.close();
        let before = view.dial.switched.take();
        let (old_model, old_effort) = before.map_or((None, None), |s| (s.model, s.effort));
        // 换模型时可能一起换强度，状态行会写明的以它为准。
        let old_effort = old_effort.filter(|_| !live);
        view.dial.switched = Some(Switched {
            model: model.or(old_model),
            effort: effort.or(old_effort),
            at: super::now(),
        });
        // 到时按 CLI 实际显示的重画一次，没换成也不会一直显示错的。
        let wait = Duration::from_millis(SETTLE.into());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// 方向键停下来就换，与拖动松手一样不用再确认。
    fn chat_nudged(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        view.dial.nudges = view.dial.nudges.wrapping_add(1);
        let nudge = view.dial.nudges;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |ui, cx| {
                let last = ui.chat(id).is_some_and(|view| {
                    let dial = &view.dial;
                    dial.nudges == nudge && dial.draft.is_some() && !dial.dragging
                });
                if last {
                    ui.chat_switch_effort(id, cx);
                }
            });
        })
        .detach();
    }

    /// 换到滑杆停着的那一档。换不了时把手退回原处。
    fn chat_switch_effort(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(view) = self.chat(id) else { return };
        let Some(slider) = self.chat_levels_of(id, view) else {
            return;
        };
        if slider.now == Some(slider.at) || slider.off.is_some() {
            if let Some(view) = self.chat_mut(id) {
                view.dial.close();
            }
            cx.notify();
            return;
        }
        let level = slider.levels[slider.at].clone();
        self.chat_use_effort(id, level, cx);
    }

    fn chat_use_effort(&mut self, id: u64, level: String, cx: &mut Context<Self>) {
        let Some(cli) = self.chat_cli(id) else { return };
        let command = cli.switch_effort(&level);
        if self.chat_setting_command(id, command, cx) {
            self.chat_switched(id, None, Some(level), cx);
        } else if let Some(view) = self.chat_mut(id) {
            view.dial.draft = None;
        }
        cx.notify();
    }

    /// 滑杆开着时的方向键、回车与 Esc。
    pub(super) fn chat_dial_key(&mut self, id: u64, name: &str, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.chat(id) else {
            return false;
        };
        let Some(panel) = view.dial.open else {
            return false;
        };
        if name == "escape" {
            if let Some(view) = self.chat_mut(id) {
                view.dial.close();
            }
            cx.notify();
            return true;
        }
        if panel != Panel::Effort {
            return false;
        }
        let Some(slider) = self.chat_levels_of(id, view) else {
            return false;
        };
        let last = slider.levels.len() - 1;
        let to = match name {
            "left" | "down" => slider.at.saturating_sub(1),
            "right" | "up" => (slider.at + 1).min(last),
            "home" => 0,
            "end" => last,
            "enter" => {
                self.chat_switch_effort(id, cx);
                return true;
            }
            _ => return false,
        };
        self.chat_draft(id, slider.levels.get(to), cx);
        self.chat_nudged(id, cx);
        true
    }

    /// 输入框右下角连成一对的两颗：模型、思考强度，以及各自的面板。
    pub(super) fn chat_engine_chips(
        &self,
        id: u64,
        view: &View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let (engine, effort) = self.chat_using(id, view);
        // 画面与记录里都读不到时照样能切换；CLI 的菜单占着画面时先不显示。
        if engine.is_none() && (view.booting || view.screen.waiting_user()) {
            return None;
        }
        let panel = self.chat_cli(id)?.panel();
        let open = view.dial.open;
        let chip = |key: &'static str, panel: Panel| {
            row()
                .id((key, id))
                .h(px(26.))
                .min_w_0()
                .gap(px(4.))
                .px(px(7.))
                .rounded_full()
                .cursor_pointer()
                .when(open == Some(panel), |el| el.bg(rgb(p.hover)))
                .when(open != Some(panel), |el| {
                    el.hover(move |s| s.bg(rgb(p.hover)))
                })
                .on_click(cx.listener(move |ui, _, window, cx| {
                    window.focus(&ui.focus, cx);
                    ui.chat_dial(id, panel, cx);
                }))
        };
        let unnamed = || self.t("模型", "Model").to_owned();
        let name = engine.map_or_else(unnamed, |engine| engine.model);
        let model = chip("chat-model", Panel::Models)
            .child(
                text(name, 12.5, p.sub)
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM),
            )
            .tooltip(p.tip(self.t("切换模型", "Change model")));
        // 模型与强度在同一个面板里选的，读不到强度就只留一颗。
        let effort = (effort.is_some() || !panel).then(|| {
            let unset = || self.t("强度", "Effort").to_owned();
            let name = effort.map_or_else(unset, |effort| models::title(&effort));
            chip("chat-effort", Panel::Effort)
                .flex_none()
                .child(text(name, 11.5, p.muted))
                .child(icon(
                    if open == Some(Panel::Effort) {
                        "ChevronUp"
                    } else {
                        "ChevronDown"
                    },
                    12.,
                    p.muted,
                ))
                .tooltip(p.tip(self.t("调整思考强度", "Adjust effort")))
        });
        let panel = open.and_then(|panel| match panel {
            Panel::Models => Some(self.chat_models(id, view, p, cx)),
            Panel::Effort => Some(self.chat_effort(id, view, p, cx)?),
        });
        Some(
            row()
                .relative()
                .min_w_0()
                .child(model)
                .children(effort)
                .children(panel.map(|panel| {
                    gpui::deferred(
                        panel
                            .absolute()
                            .bottom(px(34.))
                            .right_0()
                            .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                                if let Some(view) = ui.chat_mut(id) {
                                    view.dial.close();
                                    cx.notify();
                                }
                            })),
                    )
                    .with_priority(2)
                })),
        )
    }

    fn chat_models(&self, id: u64, view: &View, p: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let shown = self.chat_engine(id, view).map(|engine| engine.model);
        let current = shown
            .as_deref()
            .and_then(|name| models::current(&view.dial.models, name))
            .map(|model| model.id.clone());
        let line = |key: (&'static str, usize)| {
            row()
                .id(key)
                .w_full()
                .flex_none()
                .min_h(px(32.))
                .px(px(9.))
                .gap(px(8.))
                .rounded(px(7.))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(mix(p.panel, p.text, 7))))
        };
        let rows = view.dial.models.iter().enumerate().map(|(index, model)| {
            let on = current.as_ref() == Some(&model.id);
            line(("chat-model-row", index))
                .child(
                    row()
                        .w(px(13.))
                        .flex_none()
                        .children(on.then(|| icon(CHECK, 13., p.accent))),
                )
                .child(
                    text(model.name.clone(), 12.5, p.text)
                        .flex_none()
                        .when(on, |el| el.font_weight(FontWeight::MEDIUM)),
                )
                .child(
                    text(model.note.clone(), 11.5, p.muted)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .on_click(cx.listener(move |ui, _, _, cx| ui.chat_switch_model(id, index, cx)))
        });
        p.floating_menu(("chat-models", id))
            .w(px(360.))
            .child(
                col()
                    .id(("chat-models-list", id))
                    .max_h(px(280.))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(div().my(px(4.)).h(px(1.)).bg(p.menu_separator()))
            .child(
                line(("chat-model-other", 0))
                    .child(row().w(px(13.)).flex_none())
                    .child(text(self.t("其他模型…", "Other models…"), 12.5, p.sub))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(view) = ui.chat_mut(id) {
                            view.dial.close();
                        }
                        ui.chat_model(id, cx);
                    })),
            )
    }

    fn chat_effort(
        &self,
        id: u64,
        view: &View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let slider = self.chat_levels_of(id, view)?;
        let ink = accent(self.tab(id)?.tool);
        let levels = slider.levels.clone();
        let pick = move |ui: &mut Self, at: usize, cx: &mut Context<Self>| {
            ui.chat_draft(id, levels.get(at), cx);
        };
        let done = move |ui: &mut Self, cx: &mut Context<Self>| ui.chat_switch_effort(id, cx);
        let (engine, now) = self.chat_using(id, view);
        let model = engine.and_then(|e| models::current(&view.dial.models, &e.model));
        let modes = models::modes(model, now.as_deref());
        let modes = modes.into_iter().enumerate().map(|(index, mode)| {
            let on = now.as_deref() == Some(mode.as_str());
            let (zh, en) = models::note(&mode);
            row()
                .id(("chat-effort-mode", index))
                .w_full()
                .min_w_0()
                .gap(px(8.))
                .mt(px(2.))
                .px(px(9.))
                .py(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(if on { ink } else { p.line }))
                .when(on, |el| el.bg(rgb(mix(p.panel, ink, 12))))
                .cursor_pointer()
                .when(!on, |el| el.hover(move |s| s.border_color(rgb(p.muted))))
                .child(text(models::title(&mode), 12.5, p.text).flex_none())
                .child(
                    text(self.t(zh, en), 11.5, p.muted)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .when(on, |el| el.child(icon(CHECK, 12., ink)))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if on {
                        ui.chat_dial(id, Panel::Effort, cx);
                    } else {
                        ui.chat_use_effort(id, mode.clone(), cx);
                    }
                }))
        });
        Some(
            p.floating_menu(("chat-effort-panel", id))
                .w(px(280.))
                .px(px(13.))
                .py(px(11.))
                .gap(px(5.))
                .child(self.chat_slider(id, view, &slider, ink, pick, done, p, cx))
                .children(modes),
        )
    }

    /// 名称、滑杆与这一档的说明。`pick` 在点或拖到另一档时调用，`done` 在松手时调用。
    #[allow(clippy::too_many_arguments)]
    fn chat_slider(
        &self,
        id: u64,
        view: &View,
        slider: &Slider,
        ink: u32,
        pick: impl Fn(&mut Self, usize, &mut Context<Self>) + 'static,
        done: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let level = &slider.levels[slider.at];
        let (zh, en) = match slider.off {
            Some(_) => ("", ""),
            None => models::note(level),
        };
        let name = slider.off.clone();
        let name = name.unwrap_or_else(|| models::title(level));
        let small = |label: &'static str| text(label, 11., p.muted);
        col()
            .w_full()
            .min_w_0()
            .gap(px(5.))
            .child(
                row()
                    .gap(px(8.))
                    .child(text(self.t("思考强度", "Effort"), 13., p.text))
                    .child(text(name, 13., mix(p.text, ink, 78)).font_weight(FontWeight::SEMIBOLD)),
            )
            .child(
                row()
                    .justify_between()
                    .child(small(self.t("更快", "Faster")))
                    .child(small(self.t("更聪明", "Smarter"))),
            )
            .child(self.chat_track(id, view, slider, ink, pick, done, p, cx))
            .child(
                text(self.t(zh, en), 11.5, p.muted)
                    .min_h(px(17.))
                    .whitespace_normal(),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn chat_track(
        &self,
        id: u64,
        view: &View,
        slider: &Slider,
        ink: u32,
        pick: impl Fn(&mut Self, usize, &mut Context<Self>) + 'static,
        done: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let count = slider.levels.len();
        let to = slider.at as f32 / count.saturating_sub(1).max(1) as f32;
        let (glide, dragging) = (view.dial.glide.clone(), view.dial.dragging);
        let off = slider.off.is_some();
        let still = dragging || cx.reduce_motion();
        let ui: Entity<Self> = cx.entity();
        let pick = Rc::new(pick);
        let release = Rc::new(move |ui: &mut Self, cx: &mut Context<Self>| {
            if let Some(view) = ui.chat_mut(id)
                && std::mem::take(&mut view.dial.dragging)
            {
                done(ui, cx);
                cx.notify();
            }
        });
        div().w_full().h(px(TRACK)).cursor_pointer().child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    if off {
                        glide.set(None);
                        squares(bounds, None, ink, p, window);
                    } else {
                        let (at, moving) = Dial::at(&glide, to, still, Instant::now());
                        if moving {
                            window.request_animation_frame();
                        }
                        squares(bounds, Some(at), ink, p, window);
                    }
                    let (left, width) = (f32::from(bounds.left()), f32::from(bounds.size.width));
                    let place = move |x: Pixels| step(f32::from(x), left, width, count);
                    let (down, chosen) = (ui.clone(), pick.clone());
                    window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                        if phase.bubble()
                            && e.button == MouseButton::Left
                            && bounds.contains(&e.position)
                        {
                            down.update(cx, |ui, cx| {
                                if let Some(view) = ui.chat_mut(id) {
                                    view.dial.dragging = true;
                                }
                                chosen(ui, place(e.position.x), cx);
                                cx.notify();
                            });
                        }
                    });
                    // 拖出滑杆也继续跟着走，松开才停。按下到松开可能不到一帧，所以每帧都听着。
                    let held = move |ui: &Entity<Self>, cx: &gpui::App| {
                        ui.read(cx).chat(id).is_some_and(|view| view.dial.dragging)
                    };
                    let (moved, chosen, let_go) = (ui.clone(), pick.clone(), release.clone());
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                        if phase.bubble() && held(&moved, cx) {
                            let pressed = e.pressed_button == Some(MouseButton::Left);
                            moved.update(cx, |ui, cx| {
                                if pressed {
                                    chosen(ui, place(e.position.x), cx);
                                } else {
                                    let_go(ui, cx);
                                }
                            });
                        }
                    });
                    let let_go = release.clone();
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                        if phase.bubble() && e.button == MouseButton::Left && held(&ui, cx) {
                            ui.update(cx, |ui, cx| let_go(ui, cx));
                        }
                    });
                },
            )
            .size_full(),
        )
    }

    /// CLI 自己的强度选择菜单也画成滑杆。认不出至少两档时返回 None，照普通选项显示。
    pub(super) fn chat_menu_slider(
        &self,
        id: u64,
        view: &View,
        menu: &Menu,
        picked: usize,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let known = ladder(menu)?;
        let ink = accent(self.tab(id)?.tool);
        let place = |choice: usize| known.iter().position(|(index, _)| *index == choice);
        let slider = Slider {
            levels: known.iter().map(|(_, level)| (*level).to_owned()).collect(),
            at: place(picked).unwrap_or(0),
            now: place(menu.selected),
            // 选的是「More reasoning…」这类，不在滑杆上。
            off: place(picked).is_none().then(|| {
                let label = menu.choices[picked].label.as_str();
                label.split('(').next().unwrap_or(label).trim().to_owned()
            }),
        };
        let choices: Vec<usize> = known.iter().map(|(index, _)| *index).collect();
        let pick = move |ui: &mut Self, at: usize, cx: &mut Context<Self>| {
            if let Some(view) = ui.chat_mut(id)
                && view.pick != Some(choices[at])
            {
                view.pick = Some(choices[at]);
                cx.notify();
            }
        };
        let done = move |ui: &mut Self, cx: &mut Context<Self>| {
            let Some(target) = ui.chat(id).and_then(|view| view.pick) else {
                return;
            };
            ui.chat_choose(id, target, cx);
            // 终端画面更新之前，把手先停在选好的位置。
            if let Some(view) = ui.chat_mut(id) {
                view.pick = Some(target);
            }
        };
        Some(
            div()
                .w_full()
                .max_w(px(460.))
                .child(self.chat_slider(id, view, &slider, ink, pick, done, p, cx))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_snaps_to_the_nearest_step_and_past_the_ends() {
        let at = |x| step(x, 100., 200., 5);
        assert_eq!([at(100.), at(124.), at(126.), at(300.)], [0, 0, 1, 4]);
        assert_eq!([at(-50.), at(900.)], [0, 4]);
        assert_eq!(step(150., 100., 0., 1), 0);
    }

    #[test]
    fn the_new_value_gives_way_once_codex_shows_it() {
        let shown = |effort: &str| Engine {
            model: "GPT-6.3 Astra".into(),
            effort: Some(effort.into()),
        };
        let mut dial = Dial {
            switched: Some(Switched {
                model: None,
                effort: Some("max".into()),
                at: 0,
            }),
            ..Dial::default()
        };
        // 命令刚发出，状态行还是旧的。
        dial.caught_up(&shown("high"));
        assert!(dial.switched.is_some());
        dial.caught_up(&shown("max"));
        assert!(dial.switched.is_none());
        dial.switched = Some(Switched {
            model: Some("gpt-6-luna".into()),
            effort: None,
            at: 0,
        });
        dial.caught_up(&shown("max"));
        assert!(dial.switched.is_some());
    }

    #[test]
    fn the_thumb_glides_but_follows_the_pointer_while_dragged() {
        let glide = Cell::new(None);
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        assert_eq!(Dial::at(&glide, 0.25, false, start), (0.25, false));
        assert_eq!(Dial::at(&glide, 0.75, false, start), (0.25, true));
        let (half, moving) = Dial::at(&glide, 0.75, false, after(75));
        assert!(moving && half > 0.25 && half < 0.75);
        assert_eq!(Dial::at(&glide, 0.75, false, after(300)), (0.75, false));
        assert_eq!(Dial::at(&glide, 0., true, after(301)), (0., false));
    }
}
