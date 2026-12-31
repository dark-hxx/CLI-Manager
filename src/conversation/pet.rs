//! 站在输入卡上缘的像素小宠物：空闲时散步、哼歌、睡觉，工作时推着状态胶囊走，等你回答时招手。
//! 动作由 `motion` 决定，绘制在 `paint`。需要动时跟着屏幕刷新逐帧重绘，静止时不重绘；
//! 窗口不在前台、低内存模式或系统要求减少动态效果时停住。
mod bee;
mod motion;
mod paint;

use super::view::{spinner, ticking};
use crate::{model::Tool, settings::mix, style::*, workspace::Workspace};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, Canvas, Context, Div, EntityId, FontWeight,
    Pixels, Task, Window, canvas, div, prelude::*, px, relative, rgb,
};
use motion::{Frame, Mood, Motion, Pose, Track, WIDTH};
pub(super) use paint::accent;
use paint::{Body, Glyph, Shine, capsule, glide_text, glyph, moving, sprite};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

/// 身体一格的边长，全身 16×10 格。
const CELL: f32 = 2.;
/// 卡片两端留白，宠物在中间这一段活动。
const INSET: f32 = 16.;
/// 同时最多几只小号的帮忙推，一只一个运行中的子代理。
const CREW: usize = 3;
const CREW_GAP: f32 = 18.;
/// 高刷新率屏幕上隔几帧画一次，约每秒 60 到 72 帧。
const FRAME: Duration = Duration::from_millis(12);
/// 间隔短于它的动作逐帧画，更长的用定时器等。
const SMOOTH: f64 = 40.;
const SMASHED: Duration = Duration::from_millis(760);
/// 停不下来时，被打碎的胶囊过这么久再露出来。
const REBUILT: Duration = Duration::from_secs(4);

type Spot = Rc<Cell<Option<Bounds<Pixels>>>>;

struct Smash {
    at: Instant,
    /// 打碎那一刻胶囊的宽度与偏移。
    width: f32,
    shift: f32,
}

/// 设置页预览用的静态像素小宠物图案。
pub(crate) fn preview_sprite(tool: Tool, cell: f32) -> Canvas<()> {
    sprite(tool, Pose::Stand, cell)
}

pub(super) struct Pet {
    motion: RefCell<Motion>,
    began: Instant,
    /// 活动范围，与胶囊没有被推动时的位置。
    rail: Spot,
    pill: Spot,
    /// 上一帧的状态与草稿长度。
    seen: Cell<(Mood, usize)>,
    shift: Cell<f32>,
    /// 上次画在哪里，用来判断朝哪边移动。
    place: Cell<f32>,
    rightward: Cell<bool>,
    cheer: Cell<bool>,
    smash: Option<Smash>,
    /// 等下一个动作的定时器，每次绘制换新的。
    wake: Rc<RefCell<Option<Task<()>>>>,
}

impl Default for Pet {
    fn default() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |time| time.as_nanos() as u64);
        Self {
            motion: RefCell::new(Motion::new(seed)),
            began: Instant::now(),
            rail: Rc::default(),
            pill: Rc::default(),
            seen: Cell::default(),
            shift: Cell::default(),
            place: Cell::default(),
            rightward: Cell::default(),
            cheer: Cell::default(),
            smash: None,
            wake: Rc::default(),
        }
    }
}

impl Pet {
    fn now(&self) -> f64 {
        self.began.elapsed().as_secs_f64() * 1000.
    }

    fn smashed(&self) -> bool {
        self.smash
            .as_ref()
            .is_some_and(|smash| smash.at.elapsed() < REBUILT)
    }

    /// 新的一轮：胶囊重新完整出现。
    pub(super) fn renew(&mut self) {
        self.smash = None;
    }

    /// 正在往右走。
    fn rightward(&self, at: f32, walking: bool) -> bool {
        let step = at - self.place.replace(at);
        if step.abs() > 0.01 {
            self.rightward.set(step > 0.);
        }
        walking && self.rightward.get()
    }

    fn track(&self) -> Track {
        let Some(rail) = self.rail.get() else {
            return Track::default();
        };
        let left = f32::from(rail.left());
        Track {
            width: f32::from(rail.size.width),
            pill: self.pill.get().map(|pill| {
                (
                    f32::from(pill.left()) - left,
                    f32::from(pill.right()) - left,
                )
            }),
        }
    }

    /// 推进到现在。胶囊没有显示时传 `false`。
    fn advance(&self, mood: Mood, draft: usize, pill: bool) -> Frame {
        let now = self.now();
        if !pill {
            self.pill.set(None);
        }
        let mut motion = self.motion.borrow_mut();
        let (before, written) = self.seen.replace((mood, draft));
        motion.set_mood(mood, pill, now);
        if draft != written && draft > 0 {
            motion.typed(now);
        }
        let done = (before, mood) == (Mood::Working, Mood::Idle) && !self.smashed();
        if self.cheer.take() || done {
            motion.cheer(now);
        }
        let frame = motion.tick(now, self.track());
        self.shift.set(frame.pill_offset_px);
        frame
    }

    /// 距下一次画面变化的毫秒数。
    fn wait(&self) -> f64 {
        let wait = self.motion.borrow().next_wake(self.now());
        match &self.smash {
            Some(smash) => {
                let left = REBUILT.saturating_sub(smash.at.elapsed());
                wait.min(left.as_secs_f64() * 1000. + 16.)
            }
            None => wait,
        }
    }
}

/// 下一次屏幕刷新时重绘；刷新率很高时隔几帧一次。
fn next_frame(window: &Window, view: EntityId, since: Instant) {
    window.on_next_frame(move |window, cx| {
        if since.elapsed() >= FRAME {
            cx.notify(view);
        } else {
            next_frame(window, view, since);
        }
    });
}

fn schedule(
    wait: f64,
    view: EntityId,
    slot: &RefCell<Option<Task<()>>>,
    window: &Window,
    cx: &App,
) {
    if wait <= SMOOTH {
        slot.take();
        next_frame(window, view, Instant::now());
        return;
    }
    let wait = Duration::from_secs_f64(wait / 1000.);
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        cx.update(|cx| cx.notify(view));
    });
    slot.replace(Some(task));
}

fn probe(spot: &Spot) -> Canvas<()> {
    let spot = spot.clone();
    canvas(move |bounds, _, _| spot.set(Some(bounds)), |_, (), _, _| {})
        .absolute()
        .inset_0()
}

/// 冒出来往上飘的小图：先亮起来，再慢慢淡掉。
fn drift(t: f32) -> f32 {
    if t < 0.25 {
        t / 0.25
    } else {
        1. - (t - 0.25) / 0.75
    }
}

/// 身后到活动范围右端之间站得下几只小号的。
fn crew(running: usize, room: f32) -> usize {
    running.min(CREW).min((room / CREW_GAP).max(0.) as usize)
}

impl Workspace {
    fn pet_on(&self, id: u64) -> bool {
        self.chat_options().pet && self.chat(id).is_some_and(|view| view.alive)
    }

    fn still(&self, cx: &App) -> bool {
        cx.reduce_motion() || self.prefs.appearance.low_memory
    }

    /// 上方的卡片要让出多高，才不会被宠物挡住。
    pub(super) fn pet_room(&self, id: u64) -> f32 {
        match self.tab(id).map(|tab| tab.tool) {
            _ if !self.pet_on(id) => 10.,
            // 扬起的翅膀更高。
            Some(Tool::Agy) => 38.,
            _ => 28.,
        }
    }

    /// 空白页上的图标：开着小宠物时由它打招呼。
    pub(super) fn chat_greeting(&self, id: u64) -> Option<Canvas<()>> {
        let tab = self.tab(id).filter(|_| self.pet_on(id))?;
        Some(sprite(tab.tool, Pose::Wave, 4.))
    }

    /// 按下停止：跳起来把胶囊打碎。
    pub(super) fn pet_smash(&mut self, id: u64, cx: &Context<Self>) {
        if !self.pet_on(id) || self.still(cx) {
            return;
        }
        let Some(view) = self.chat_mut(id).filter(|view| view.working) else {
            return;
        };
        let pet = &mut view.pet;
        if let Some(pill) = pet.pill.get()
            && !pet.smashed()
        {
            pet.smash = Some(Smash {
                at: Instant::now(),
                width: f32::from(pill.size.width),
                shift: pet.shift.get(),
            });
            pet.cheer.set(true);
        }
    }

    /// 输入卡上缘的一层：运行状态的胶囊，以及推着它走的小宠物。
    pub(super) fn chat_perch(
        &self,
        id: u64,
        view: &super::View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let status = view.working.then(|| view.since()).flatten();
        let tool = self.tab(id).map(|tab| tab.tool);
        let Some(tool) = tool.filter(|_| self.pet_on(id)) else {
            view.pet.shift.set(0.);
            let pill = status.map(|since| self.chat_pill(id, view, since, None, p));
            return pill.into_iter().collect();
        };
        let pet = &view.pet;
        let still = self.still(cx);
        let asking = view.screen.waiting_user();
        let mood = match (asking, view.working) {
            (true, _) => Mood::Asking,
            (_, true) => Mood::Working,
            _ => Mood::Idle,
        };
        let status = status.filter(|_| !pet.smashed());
        let frame = if still {
            pet.shift.set(0.);
            Frame::still(mood)
        } else {
            let draft = view.composer.text().len();
            pet.advance(mood, draft, status.is_some())
        };
        let running = !still && self.in_front();
        let pill = status.map(|since| self.chat_pill(id, view, since, Some((tool, running)), p));
        let body = self.pet_body(id, view, tool, frame, running, p, cx);
        // 从胶囊左边走过来时，先画在它后面。
        let mut layers: Vec<AnyElement> = Vec::new();
        if frame.behind_pill {
            layers.push(body.into_any_element());
            layers.extend(pill);
        } else {
            layers.extend(pill);
            layers.push(body.into_any_element());
        }
        layers
    }

    fn chat_pill(
        &self,
        id: u64,
        view: &super::View,
        since: i64,
        pet: Option<(Tool, bool)>,
        p: Theme,
    ) -> AnyElement {
        let (name, effort, label) = self.chat_activity(id, view);
        let face = mix(p.panel, p.accent, 7);
        let edge = mix(p.line, p.accent, 25);
        let dx = view.pet.shift.get();
        let elapsed = view.pet.began.elapsed();
        let shine = pet
            .is_some_and(|(_, running)| running)
            .then(|| Shine::new(elapsed, mix(p.text, p.accent, 55)));
        let shine = shine.as_ref();
        let badge = match pet {
            Some((tool, _)) => {
                let pose = match elapsed.as_millis() / 280 % 2 {
                    0 => Pose::Stand,
                    _ => Pose::Step,
                };
                moving(tool, pose, 1., move |bounds| {
                    let left = Some(f32::from(bounds.left()) + dx);
                    let body = Body {
                        left,
                        ..Body::default()
                    };
                    (body, None)
                })
                .into_any_element()
            }
            None => spinner(13., p.accent),
        };
        let clock = super::timeline::duration(super::now() - since);
        let words = row()
            .relative()
            .gap(px(8.))
            .text_size(gpui::rems(12. / 16.))
            .children(shine.map(Shine::span))
            .child(
                row()
                    .gap(px(4.))
                    .child(
                        glide_text(name, dx, shine)
                            .text_color(rgb(p.text))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .children(effort.map(|effort| {
                        glide_text(effort, dx, shine)
                            .text_size(gpui::rems(11. / 16.))
                            .text_color(rgb(p.sub))
                    })),
            )
            .child(
                glide_text(label, dx, shine)
                    .text_color(rgb(p.text))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(glide_text("·", dx, shine).text_color(rgb(p.muted)))
            .map(|el| match pet {
                Some((_, true)) => el.child(glide_text(clock, dx, shine).text_color(rgb(p.muted))),
                // 窗口在后台时动画停下，胶囊可能正停在半路，计时要跟着它。
                _ => el.child(div().relative().left(px(dx)).child(ticking(
                    ("chat-clock", id),
                    since,
                    p,
                ))),
            });
        row()
            .absolute()
            .bottom(relative(1.))
            .left_0()
            .right_0()
            .mb(px(6.))
            .justify_center()
            .child(
                row()
                    .relative()
                    .h(px(30.))
                    .px(px(13.))
                    .gap(px(8.))
                    .whitespace_nowrap()
                    .child(capsule(dx, face, edge))
                    .child(probe(&view.pet.pill))
                    .child(badge)
                    .child(words),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn pet_body(
        &self,
        id: u64,
        view: &super::View,
        tool: Tool,
        frame: Frame,
        running: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let pet = &view.pet;
        let ink = accent(tool);
        let rail = pet.rail.get();
        let width = rail.map_or(0., |rail| f32::from(rail.size.width));
        // 移动时按小数位置画，停下后对齐到像素。
        let center = frame
            .center_px
            .or_else(|| (frame.walking && width > 0.).then_some(width * frame.pos_pct / 100.));
        let body = Body {
            lift: frame.lift_px,
            scale: frame.scale,
            lean: frame.lean_deg,
            left: None,
            // 只有蜂后分左右，图案默认朝左。
            flip: tool == Tool::Agy
                && pet.rightward(
                    center.unwrap_or(width * frame.pos_pct / 100.),
                    frame.walking,
                ),
        };
        let place = {
            let rail = pet.rail.clone();
            move |_: Bounds<Pixels>| {
                let Some(rail) = rail.get() else {
                    return (body, None);
                };
                let left = f32::from(rail.left());
                let body = Body {
                    left: center.map(|center| left + center - WIDTH / 2.),
                    ..body
                };
                let edge = f32::from(rail.size.width);
                let clip = frame.clip.map(|(from, to)| {
                    let x = |v: f32| left + v.clamp(-edge, edge * 2.);
                    (x(from), x(to))
                });
                (body, clip)
            }
        };
        let float = |kind, t: f32, cell: f32| {
            div()
                .opacity(drift(t).clamp(0., 1.))
                .child(glyph(kind, ink, cell, (5. * t, 12. * t)))
        };
        let head = |el: Div| el.absolute().left(px(WIDTH - 3.)).top(px(-4.));
        let sprite = div()
            .id(("chat-pet", id))
            .absolute()
            .bottom_0()
            .map(|el| match center {
                Some(center) => el.left(px(center)),
                None => el.left(relative(frame.pos_pct / 100.)),
            })
            .ml(px(-WIDTH / 2.))
            .w(px(WIDTH))
            .h(px(10. * CELL))
            .opacity(frame.opacity)
            .on_hover(cx.listener(move |ui, over: &bool, _, cx| {
                if let Some(view) = ui.chat(id) {
                    let now = view.pet.now();
                    view.pet.motion.borrow_mut().hover(*over, now);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |ui, _, _, cx| {
                if let Some(view) = ui.chat(id) {
                    let now = view.pet.now();
                    view.pet.motion.borrow_mut().click(now);
                    cx.notify();
                }
            }))
            .child(moving(tool, frame.pose, CELL, place))
            // 蜂后睡着的图案自带一个 Z。
            .when_some(frame.zzz.filter(|_| tool != Tool::Agy), |el, (a, b)| {
                el.child(
                    head(row().items_end().gap(px(2.)))
                        .child(float(Glyph::Snore, a.max(0.), 1.5))
                        .child(float(Glyph::Snore, b.max(0.), 2.)),
                )
            })
            .when_some(frame.note, |el, t| {
                el.child(head(div()).child(float(Glyph::Note, t, 1.6)))
            })
            .when_some(frame.ask, |el, t| {
                let bob = 1. - (t * std::f32::consts::TAU).cos();
                let query = glyph(Glyph::Query, ink, CELL, (0., bob));
                // 蜂后的尾刺伸出一点。
                let gap = if tool == Tool::Agy { 7. } else { 2. };
                el.child(div().absolute().left(px(WIDTH + gap)).top_0().child(query))
            })
            .when_some(frame.spark, |el, t| {
                let spark = glyph(Glyph::Spark, ink, CELL, (0., 9. * t));
                el.child(
                    div()
                        .absolute()
                        .left(px(-8.))
                        .top(px(-10.))
                        .opacity(drift(t).clamp(0., 1.))
                        .child(spark),
                )
            });
        // 贴上胶囊之后，小号的跟在身后一起推。
        let tail = center
            .filter(|_| frame.center_px.is_some() && !frame.walking)
            .map(|center| center + WIDTH / 2. + 3.);
        let helpers = tail.into_iter().flat_map(|tail| {
            let count = crew(self.linked_agent_count(id), width - tail);
            (0..count).map(move |i| (i, tail + i as f32 * CREW_GAP))
        });
        let helpers = helpers.map(|(i, x)| {
            // 隔一只迈另一只脚，看起来不是同一张图。
            let pose = match (frame.pose, i % 2) {
                (Pose::Step, 1) | (Pose::Stand, 0) => Pose::Stand,
                _ => Pose::Step,
            };
            let rail = pet.rail.clone();
            let lean = frame.lean_deg;
            div()
                .absolute()
                .bottom_0()
                .left(px(x))
                .child(moving(tool, pose, 1., move |bounds| {
                    let left = rail
                        .get()
                        .map_or(f32::from(bounds.left()), |rail| f32::from(rail.left()) + x);
                    let body = Body {
                        lean,
                        left: Some(left),
                        ..Body::default()
                    };
                    (body, None)
                }))
        });
        let shards = pet
            .smash
            .as_ref()
            .filter(|smash| smash.at.elapsed() < SMASHED)
            .map(|smash| shards(smash.at.duration_since(pet.began), smash, p));
        let (slot, view, wait) = (pet.wake.clone(), cx.entity_id(), pet.wait());
        div()
            .absolute()
            .bottom(relative(1.))
            .left(px(INSET))
            .right(px(INSET))
            .h(px(22.))
            .mb(px(-1.))
            .child(probe(&pet.rail))
            .children(running.then(|| {
                canvas(
                    move |_, window, cx| schedule(wait, view, &slot, window, cx),
                    |_, (), _, _| {},
                )
                .absolute()
            }))
            .children(shards)
            .children(helpers)
            .child(sprite)
    }
}

/// 碎片往两边飞、落下、淡掉。
fn shards(key: Duration, smash: &Smash, p: Theme) -> impl IntoElement + use<> {
    let (width, shift) = (smash.width, smash.shift);
    let edge = mix(p.line, p.accent, 25);
    let face = mix(p.panel, p.accent, 7);
    // 0 → 1 → 0，上去慢下来，落下越来越快。
    let arc = |t: f32| {
        let k = if t < 0.45 {
            1. - t / 0.45
        } else {
            (t - 0.45) / 0.55
        };
        1. - k * k
    };
    div()
        .absolute()
        .bottom(px(5.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .relative()
                .left(px(shift))
                .w(px(width))
                .h(px(30.))
                .with_animation(
                    ("chat-shards", key.as_millis() as usize),
                    Animation::new(Duration::from_millis(700)),
                    move |el, t| {
                        el.children((0..12u32).map(|i| {
                            let (column, row) = ((i % 4) as f32, (i / 4) as f32);
                            // 每片固定的一点差别，不必存随机数。
                            let jitter = (i * 7 % 5) as f32;
                            let away = (column - 1.5) * (18. + jitter * 3.) * t;
                            let up = -(10. + jitter * 3.) * arc((t / 0.7).min(1.));
                            let fall = (26. + jitter * 5.) * ((t - 0.35).max(0.) / 0.65).powi(2);
                            div()
                                .absolute()
                                .left(px(column * width / 4. + away))
                                .top(px(row * 10. + up + fall))
                                .w(px(width / 4.))
                                .h(px(10.))
                                .border_1()
                                .border_color(rgb(edge))
                                .bg(rgb(face))
                                .opacity(1. - ((t - 0.35).max(0.) / 0.65))
                        }))
                    },
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_only_stand_where_there_is_room_behind() {
        assert_eq!(crew(0, 200.), 0);
        assert_eq!(crew(9, 200.), CREW);
        assert_eq!(crew(2, 200.), 2);
        assert_eq!(crew(3, 20.), 1);
        assert_eq!(crew(3, -5.), 0);
    }

    #[test]
    fn it_only_asks_for_smooth_frames_while_something_moves() {
        let pet = Pet::default();
        pet.advance(Mood::Idle, 0, false);
        assert!(pet.wait() > SMOOTH);
        pet.advance(Mood::Working, 0, true);
        assert!(pet.wait() <= SMOOTH);
        // 做完一轮原地跳一下。
        pet.advance(Mood::Idle, 0, false);
        assert!(pet.wait() <= SMOOTH);
    }
}
