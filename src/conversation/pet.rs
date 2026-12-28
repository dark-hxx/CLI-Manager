//! 站在输入卡上缘的像素小宠物：空闲时散步、休息、睡觉，工作时推着状态胶囊走，等你回答时招手。
//! 图案与走法来自 Tap Code（Apache-2.0，见 `assets/THIRD-PARTY.txt`）。
//! 一格一格地动，由一个定时器推进；看不见、窗口不在前台或系统要求减少动态效果时停住。
use super::view::spinner;
use crate::{model::Tool, settings::mix, style::*, workspace::Workspace};
use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, Canvas, Context, Div, canvas, div, fill, point,
    prelude::*, px, relative, rgb, size,
};
use std::{
    cell::Cell,
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};

/// 一格像素画成几个点；身体是 16×10 格。
const CELL: f32 = 2.;
const WIDTH: f32 = 16. * CELL;
/// 走一步的距离，正好是一格。
const STEP: f32 = CELL;
/// 原位离输入卡右缘多远。
const HOME: f32 = 26.;
/// 胶囊最多离开正中几步。
const PUSH: i32 = 30;
/// 同时最多几只小号的帮忙推，一只一个运行中的子代理。
const CREW: usize = 3;
const CREW_GAP: f32 = 18.;
const SLEEP_AFTER: Duration = Duration::from_secs(60);
/// 睡着这么久之后连 Z 也不再飘，空闲窗口不必一直重画。
const DEEP_SLEEP: Duration = Duration::from_secs(90);
const PAUSED: Duration = Duration::from_secs(1);
const SMASHED: Duration = Duration::from_millis(760);
/// 停不下来时，被打碎的胶囊过这么久再露出来。
const REBUILT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Mood {
    #[default]
    Idle,
    Working,
    Asking,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Pose {
    #[default]
    Stand,
    Step,
    Blink,
    Rest,
    Hello,
    Sit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Act {
    #[default]
    None,
    /// 1 往左推（前倾），-1 往右拉（后仰）。
    Push(i32),
    Sing,
    Sleep,
    Ask,
}

/// 画面上看得出来的部分，没变就不重画。距离都以步计，往左为正。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Look {
    x: i32,
    pill: i32,
    pose: Pose,
    act: Act,
    phase: u8,
}

/// 卡片与胶囊画出来有多宽，供下一步判断走到哪里。
#[derive(Default)]
struct Stage {
    host: Cell<f32>,
    pill: Cell<f32>,
}

struct Smash {
    at: Instant,
    /// 打碎那一刻胶囊的宽度与偏移。
    width: f32,
    shift: f32,
}

pub(super) struct Pet {
    look: Look,
    mood: Mood,
    draft: usize,
    /// 散步：方向、这一段还剩几步、上次休息后走了几步、走多少步休息一次。
    dir: i32,
    left: u32,
    walked: u32,
    tired: u32,
    pause: u32,
    queue: VecDeque<(Pose, u64)>,
    seed: u32,
    idle: Instant,
    hops: usize,
    hopped: Option<Instant>,
    smash: Option<Smash>,
    stage: Rc<Stage>,
}

/// 这一刻的处境。
struct Scene {
    mood: Mood,
    draft: usize,
    idle: Duration,
    host: f32,
    pill: f32,
}

impl Default for Pet {
    fn default() -> Self {
        Self {
            look: Look::default(),
            mood: Mood::Idle,
            draft: 0,
            dir: 1,
            left: 0,
            walked: 0,
            tired: 80,
            pause: 0,
            queue: VecDeque::new(),
            seed: 0x9e37_79b9,
            idle: Instant::now(),
            hops: 0,
            hopped: None,
            smash: None,
            stage: Rc::default(),
        }
    }
}

impl Pet {
    fn between(&mut self, low: u32, high: u32) -> u32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        low + self.seed % (high - low + 1)
    }

    fn chance(&mut self, percent: u32) -> bool {
        self.between(0, 99) < percent
    }

    fn hop(&mut self) {
        self.hops += 1;
        self.hopped = Some(Instant::now());
        self.idle = Instant::now();
    }

    fn flip(&mut self) {
        self.look.pose = match self.look.pose {
            Pose::Step => Pose::Stand,
            _ => Pose::Step,
        };
    }

    /// 走一步，返回多久之后再走下一步。
    fn tick(&mut self, scene: &Scene) -> Duration {
        self.look.phase = self.look.phase.wrapping_add(1) % 4;
        if scene.mood != Mood::Working {
            self.look.pill = 0;
            self.pause = 0;
        }
        let wait = match scene.mood {
            Mood::Asking => {
                self.look.act = Act::Ask;
                self.look.pose = match self.look.pose {
                    Pose::Hello => Pose::Stand,
                    _ => Pose::Hello,
                };
                420
            }
            Mood::Working if scene.pill > 0. => self.push(scene),
            Mood::Working => self.walk(scene, true),
            Mood::Idle if scene.idle >= SLEEP_AFTER => {
                self.look.act = Act::Sleep;
                self.look.pose = Pose::Rest;
                if scene.idle >= DEEP_SLEEP {
                    self.look.phase = 1;
                }
                500
            }
            Mood::Idle if scene.draft > 0 => {
                self.look.act = Act::Sing;
                self.look.pose = Pose::Sit;
                400
            }
            Mood::Idle => self.walk(scene, false),
        };
        Duration::from_millis(wait)
    }

    /// 不走动时，只按处境换样子。
    fn settle(&mut self, scene: &Scene) {
        let (act, pose) = match scene.mood {
            Mood::Asking => (Act::Ask, Pose::Hello),
            Mood::Idle if scene.idle >= SLEEP_AFTER => (Act::Sleep, Pose::Rest),
            _ => (Act::None, Pose::Stand),
        };
        self.look = Look {
            act,
            pose,
            phase: 1,
            ..Look::default()
        };
    }

    /// 先赶到胶囊右边，贴住之后和它一起左右移动。
    fn push(&mut self, scene: &Scene) -> u64 {
        let target = touch(scene.host, scene.pill);
        let room = reach(scene.host, scene.pill);
        self.look.pill = self.look.pill.clamp(-room, room);
        let gap = target + self.look.pill - self.look.x;
        if gap != 0 {
            self.look.act = Act::None;
            self.look.x += gap.signum() * gap.abs().min(2);
            self.flip();
            return 80;
        }
        self.look.act = Act::Push(self.dir);
        if self.pause > 0 {
            self.pause -= 1;
            self.look.pose = Pose::Stand;
            return 300;
        }
        if room == 0 {
            self.flip();
            return 400;
        }
        let next = self.look.pill + self.dir;
        if next.abs() > room {
            self.dir = -self.dir;
            self.pause = self.between(2, 4);
            self.look.pose = Pose::Stand;
            return 300;
        }
        self.look.pill = next;
        self.look.x = target + next;
        self.flip();
        if self.chance(4) {
            self.pause = self.between(2, 5);
        }
        160
    }

    fn walk(&mut self, scene: &Scene, busy: bool) -> u64 {
        self.look.act = Act::None;
        let room = ((scene.host * 0.4).min(300.) - WIDTH - HOME).max(0.);
        let room = (room / STEP) as i32;
        if self.look.x > room {
            // 刚推完胶囊，或窗口变窄：先走回来。
            self.look.x -= (self.look.x - room).min(2);
            self.flip();
            return 80;
        }
        if busy {
            self.queue.retain(|(pose, _)| *pose != Pose::Rest);
        }
        if let Some((pose, wait)) = self.queue.pop_front() {
            self.look.pose = pose;
            return wait;
        }
        if self.left == 0 || room == 0 {
            self.dir = match self.look.x {
                x if x <= 0 => 1,
                x if x >= room => -1,
                _ if self.chance(35) => -self.dir,
                _ => self.dir,
            };
            self.left = match (room, busy) {
                (0, _) => 0,
                (_, true) => self.between(10, 40),
                (_, false) => self.between(6, 24),
            };
            self.look.pose = Pose::Stand;
            if busy {
                return if self.chance(25) { 250 } else { 100 };
            }
            if self.walked >= self.tired {
                self.look.pose = Pose::Rest;
                self.walked = 0;
                self.tired = self.between(60, 120);
                self.queue.push_back((Pose::Stand, 300));
                return u64::from(self.between(6000, 11000));
            }
            let pause = u64::from(self.between(700, 2400));
            if self.chance(35) {
                self.look.pose = Pose::Blink;
                self.queue.push_back((Pose::Stand, pause - 140));
                return 140;
            }
            if room == 0 {
                self.walked += 8;
            }
            return pause;
        }
        let mut next = self.look.x + self.dir;
        if !(0..=room).contains(&next) {
            self.dir = -self.dir;
            next = self.look.x + self.dir;
        }
        self.look.x = next;
        self.left -= 1;
        self.walked += 1;
        self.flip();
        if busy { 100 } else { 200 }
    }

    /// 胶囊此刻要不要先藏起来。
    pub(super) fn smashed(&self) -> bool {
        self.smash
            .as_ref()
            .is_some_and(|smash| smash.at.elapsed() < REBUILT)
    }

    pub(super) fn shift(&self) -> f32 {
        self.look.pill as f32 * STEP
    }
}

/// 贴着胶囊右缘时离原位几步。
fn touch(host: f32, pill: f32) -> i32 {
    // 身体两侧各有两格是手臂，压进胶囊一点才像推着它。
    let edge = (host + pill) / 2. - CELL;
    (((host - HOME - WIDTH) - edge) / STEP).round() as i32
}

/// 胶囊左右各能移几步：不碰到卡片两端，宠物也不越过原位。
fn reach(host: f32, pill: f32) -> i32 {
    let side = ((host - pill) / 2. - 12.) / STEP;
    PUSH.min(side as i32).min(touch(host, pill)).max(0)
}

/// 身后到卡片右缘之间站得下几只小号的。
fn crew(running: usize, x: i32) -> usize {
    let behind = (HOME + x as f32 * STEP - 8.).max(0.) / CREW_GAP;
    running.min(CREW).min(behind as usize)
}

type Art = [u16; 10];

/// 每两行一样的图案只写一次。
const fn doubled(rows: [u16; 5]) -> Art {
    let mut art = [0; 10];
    let mut i = 0;
    while i < 10 {
        art[i] = rows[i / 2];
        i += 1;
    }
    art
}

// 顺序同 `Pose`：站、迈步、眨眼、趴下、招手、坐下。每位一格，最高位在左。
const CRAB: [Art; 6] = [
    doubled([
        0b0011111111111100,
        0b0011011111101100,
        0b1111111111111111,
        0b0011111111111100,
        0b0001010000101000,
    ]),
    doubled([
        0b0011111111111100,
        0b0011011111101100,
        0b1111111111111111,
        0b0011111111111100,
        0b0010100000010100,
    ]),
    doubled([
        0b0011111111111100,
        0b0011111111111100,
        0b1111111111111111,
        0b0011111111111100,
        0b0001010000101000,
    ]),
    [
        0,
        0,
        0b0011111111111100,
        0b0011111111111100,
        0b0011111111111100,
        0b0010011111100100,
        0b1111111111111111,
        0b1111111111111111,
        0b0011111111111100,
        0b0011111111111100,
    ],
    doubled([
        0b1011111111111101,
        0b1111011111101111,
        0b0011111111111100,
        0b0011111111111100,
        0b0001010000101000,
    ]),
    doubled([
        0,
        0b0011111111111100,
        0b0011011111101100,
        0b1111111111111111,
        0b0011111111111100,
    ]),
];
const CODEX: [Art; 6] = [
    doubled([
        0b0001111111111000,
        0b0111011111111110,
        0b1111101111111111,
        0b0111011000011110,
        0b0001111111111000,
    ]),
    doubled([
        0b0000111111110000,
        0b0111011111111110,
        0b1111101111111111,
        0b0111011000011110,
        0b0011111111111100,
    ]),
    doubled([
        0b0001111111111000,
        0b0111011111111110,
        0b1111101111111111,
        0b0111011111111110,
        0b0001111111111000,
    ]),
    [
        0,
        0,
        0b0001111111111000,
        0b0001111111111000,
        0b0111111111111110,
        0b0111001111001110,
        0b1111111111111111,
        0b1111111111111111,
        0b0011111111111100,
        0b0011111111111100,
    ],
    doubled([
        0b0001111111111000,
        0b0111011111101110,
        0b1111101111011111,
        0b0111011001101110,
        0b0001111111111000,
    ]),
    doubled([
        0,
        0b0001111111111000,
        0b0111001111001110,
        0b1111111111111111,
        0b0011111111111100,
    ]),
];
const CORAL: u32 = 0xd97757;
const VIOLET: [u32; 5] = [0xa6a5ff, 0x90a1ff, 0x7a9dff, 0x6078ff, 0x4653ff];

// 头上冒出来的小图，低位对齐。
const SNORE: (u32, &[u16]) = (4, &[0b1111, 0b0010, 0b0100, 0b1111]);
const NOTE: (u32, &[u16]) = (5, &[0b00110, 0b00101, 0b00100, 0b11100, 0b11100]);
const QUERY: (u32, &[u16]) = (4, &[0b0110, 0b1001, 0b0001, 0b0010, 0, 0b0010]);

/// 按格子画成对齐的方块，不缩放图片，边缘始终是硬的。`lean` 是头部比脚往左偏的点数。
fn pixels(
    (columns, rows): (u32, &'static [u16]),
    ink: impl Fn(usize) -> u32 + 'static,
    cell: f32,
    lean: f32,
) -> Canvas<()> {
    let count = rows.len();
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            for (y, &row) in rows.iter().enumerate() {
                let slant = (lean * (count - 1 - y) as f32 / count as f32).round();
                let mut x = 0;
                while x < columns {
                    let on = |x: u32| row >> (columns - 1 - x) & 1 == 1;
                    let start = x;
                    while x < columns && on(x) {
                        x += 1;
                    }
                    if x > start {
                        let at = point(px(start as f32 * cell - slant), px(y as f32 * cell));
                        let area = size(px((x - start) as f32 * cell), px(cell));
                        window.paint_quad(fill(Bounds::new(bounds.origin + at, area), rgb(ink(y))));
                    }
                    x += 1;
                }
            }
        },
    )
    .flex_none()
    .w(px(columns as f32 * cell))
    .h(px(count as f32 * cell))
}

fn sprite(tool: Tool, pose: Pose, cell: f32, lean: f32) -> Canvas<()> {
    let codex = tool == Tool::Codex;
    let art = if codex { &CODEX } else { &CRAB };
    // 坐着和趴着时整个身子低一截，颜色跟着往下移。
    let low = matches!(pose, Pose::Rest | Pose::Sit);
    let ink = move |y: usize| match (codex, y / 2, low) {
        (false, ..) => CORAL,
        (true, 4, _) => VIOLET[4],
        (true, band, true) => VIOLET[band.saturating_sub(1)],
        (true, band, false) => VIOLET[band],
    };
    pixels((16, &art[pose as usize]), ink, cell, lean)
}

fn accent(tool: Tool) -> u32 {
    if tool == Tool::Codex {
        VIOLET[2]
    } else {
        CORAL
    }
}

/// 胶囊里跟着跑的小号。
fn runner(id: u64, tool: Tool) -> AnyElement {
    div()
        .flex_none()
        .w(px(16.))
        .h(px(10.))
        .with_animation(
            ("chat-runner", id),
            Animation::new(Duration::from_millis(560))
                .repeat()
                .with_steps(2),
            move |el, step| {
                let pose = if step < 0.5 { Pose::Stand } else { Pose::Step };
                el.child(sprite(tool, pose, 1., 0.))
            },
        )
        .into_any_element()
}

/// 量一个相对定位元素的宽度，留给下一步用。
fn measure(stage: &Rc<Stage>, part: fn(&Stage) -> &Cell<f32>) -> Canvas<()> {
    let stage = stage.clone();
    canvas(
        move |bounds, _, _| part(&stage).set(f32::from(bounds.size.width)),
        |_, (), _, _| {},
    )
    .absolute()
    .size_full()
}

/// 0 → 1 → 0，上去慢下来，落下越来越快。
fn arc(t: f32) -> f32 {
    if t < 0.45 {
        let k = 1. - t / 0.45;
        1. - k * k
    } else {
        let k = (t - 0.45) / 0.55;
        1. - k * k
    }
}

impl Workspace {
    fn pet_on(&self, id: u64) -> bool {
        self.chat_setting("showPet") && self.chat(id).is_some_and(|view| view.alive)
    }

    /// 上方的卡片要让出多高，才不会被宠物挡住。
    pub(super) fn pet_room(&self, id: u64) -> f32 {
        if self.pet_on(id) { 28. } else { 10. }
    }

    /// 空白页上的图标：开着小宠物时由它打招呼。
    pub(super) fn chat_greeting(&self, id: u64) -> Option<Canvas<()>> {
        let tab = self.tab(id).filter(|_| self.pet_on(id))?;
        Some(sprite(tab.tool, Pose::Hello, 4., 0.))
    }

    /// 胶囊左边的转动标记；开着小宠物时换成它的小号。
    pub(super) fn chat_badge(&self, id: u64, p: Theme) -> AnyElement {
        match self.tab(id) {
            Some(tab) if self.pet_on(id) => runner(id, tab.tool),
            _ => spinner(("chat-status", id), 13., p.accent),
        }
    }

    /// 胶囊里量宽度用的一层，不影响排版。
    pub(super) fn chat_gauge(&self, id: u64) -> Option<Canvas<()>> {
        let view = self.chat(id).filter(|_| self.pet_on(id))?;
        Some(measure(&view.pet.stage, |stage| &stage.pill))
    }

    pub(super) fn watch_pet(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(view) = self.chat(id) else { return };
        let life = std::sync::Arc::downgrade(&view.life);
        cx.spawn(async move |this, cx| {
            while life.strong_count() > 0 {
                let Ok(wait) = this.update(cx, |ui, cx| ui.pet_tick(id, cx)) else {
                    break;
                };
                cx.background_executor().timer(wait).await;
            }
        })
        .detach();
    }

    fn pet_tick(&mut self, id: u64, cx: &mut Context<Self>) -> Duration {
        if !self.in_front() || !self.visible(id) || !self.chat_shown(id) {
            return PAUSED;
        }
        let still = cx.reduce_motion() || self.prefs.appearance.low_memory;
        let on = self.pet_on(id);
        let Some(view) = self.chat_mut(id).filter(|_| on) else {
            return PAUSED;
        };
        let mood = match (view.screen.menu.is_some(), view.working) {
            (true, _) => Mood::Asking,
            (_, true) => Mood::Working,
            _ => Mood::Idle,
        };
        let draft = view.composer.text().len();
        let pet = &mut view.pet;
        let before = (pet.look, pet.hops, pet.smash.is_some());
        if mood != Mood::Working {
            pet.stage.pill.set(0.);
        }
        // CLI 往往立刻就停下，碎片要留到飞完；停不下来时胶囊再露出来。
        let kept = if mood == Mood::Working {
            REBUILT
        } else {
            SMASHED
        };
        if pet.smash.as_ref().is_some_and(|s| s.at.elapsed() >= kept) {
            pet.smash = None;
        }
        if mood != pet.mood || draft != pet.draft {
            if (pet.mood, mood) == (Mood::Working, Mood::Idle) && !still && pet.smash.is_none() {
                pet.hop();
            }
            if mood == Mood::Working && pet.mood != mood {
                pet.smash = None;
            }
            pet.idle = Instant::now();
            pet.mood = mood;
            pet.draft = draft;
            pet.queue.clear();
        }
        let scene = Scene {
            mood,
            draft,
            idle: pet.idle.elapsed(),
            host: pet.stage.host.get(),
            pill: pet.stage.pill.get(),
        };
        let wait = if still {
            pet.settle(&scene);
            PAUSED
        } else {
            pet.tick(&scene)
        };
        if before != (pet.look, pet.hops, pet.smash.is_some()) {
            cx.notify();
        }
        wait
    }

    /// 按下停止：跳起来把胶囊打碎。
    pub(super) fn pet_smash(&mut self, id: u64, cx: &Context<Self>) {
        if !self.pet_on(id) || cx.reduce_motion() || self.prefs.appearance.low_memory {
            return;
        }
        let Some(view) = self.chat_mut(id).filter(|view| view.working) else {
            return;
        };
        let pet = &mut view.pet;
        let width = pet.stage.pill.get();
        if width > 0. && !pet.smashed() {
            pet.smash = Some(Smash {
                at: Instant::now(),
                width,
                shift: pet.shift(),
            });
            pet.look.pose = Pose::Hello;
            pet.hop();
        }
    }

    /// 输入卡上缘的一层：宠物、帮忙的小号，以及打碎胶囊时的碎片。
    pub(super) fn chat_pet(
        &self,
        id: u64,
        view: &super::View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let tool = self.tab(id).filter(|_| self.pet_on(id))?.tool;
        let pet = &view.pet;
        let Look {
            x,
            pose,
            act,
            phase,
            ..
        } = pet.look;
        let ink = accent(tool);
        let odd = phase % 2 == 1;
        let lean = match act {
            Act::Push(dir) => dir as f32 * 3.,
            Act::Sing if odd => 2.,
            Act::Sing => -2.,
            _ => 0.,
        };
        let rise = f32::from(phase);
        let glyph = |art, left: f32, top: f32| {
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .child(pixels(art, move |_| ink, CELL, 0.))
        };
        let float = |art| glyph(art, WIDTH - 2. + rise, -2. - rise * 2.).opacity(1. - rise * 0.25);
        let bubble = match act {
            Act::Sleep => Some(float(SNORE)),
            Act::Sing => Some(float(NOTE)),
            Act::Ask => Some(glyph(QUERY, WIDTH + 2., if odd { -2. } else { 0. })),
            _ if pose == Pose::Rest => Some(float(SNORE)),
            _ => None,
        };
        let body = div()
            .relative()
            .child(sprite(tool, pose, CELL, lean))
            .children(bubble);
        let hopping = pet
            .hopped
            .is_some_and(|at| at.elapsed() < Duration::from_millis(600));
        let body = if hopping {
            body.with_animation(
                ("chat-pet-hop", pet.hops),
                Animation::new(Duration::from_millis(420)),
                |el, t| el.top(px(-7. * arc(t))),
            )
            .into_any_element()
        } else {
            body.into_any_element()
        };
        let running = self.linked_agent_count(id);
        let helpers = match act {
            Act::Push(_) => crew(running, x),
            _ => 0,
        };
        let right = HOME + x as f32 * STEP;
        let helpers = (0..helpers).map(|i| {
            // 隔一只迈另一只脚，看起来不是同一张图。
            let pose = match (pose, i % 2) {
                (Pose::Step, 1) | (Pose::Stand, 0) => Pose::Stand,
                _ => Pose::Step,
            };
            div()
                .absolute()
                .bottom_0()
                .right(px(right - (i + 1) as f32 * CREW_GAP))
                .child(sprite(tool, pose, 1., lean / 2.))
        });
        let shards = pet
            .smash
            .as_ref()
            .filter(|smash| smash.at.elapsed() < SMASHED)
            .map(|smash| shards(pet.hops, smash, p));
        Some(
            div()
                .absolute()
                .bottom(relative(1.))
                .left_0()
                .right_0()
                .h(px(0.))
                .child(measure(&pet.stage, |stage| &stage.host))
                .children(shards)
                .children(helpers)
                .child(
                    div()
                        .id(("chat-pet", id))
                        .absolute()
                        .bottom_0()
                        .right(px(right))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(view) = ui.chat_mut(id) {
                                view.pet.hop();
                                cx.notify();
                            }
                        }))
                        .child(body),
                ),
        )
    }
}

/// 碎片往两边飞、落下、淡掉。
fn shards(key: usize, smash: &Smash, p: Theme) -> impl IntoElement + use<> {
    let (width, shift) = (smash.width, smash.shift);
    let edge = mix(p.line, p.accent, 25);
    let face = mix(p.panel, p.accent, 7);
    div()
        .absolute()
        .bottom(px(6.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .relative()
                .left(px(-shift))
                .w(px(width))
                .h(px(30.))
                .with_animation(
                    ("chat-shards", key),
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

    const HOST: f32 = 800.;
    const PILL: f32 = 160.;

    fn scene(mood: Mood) -> Scene {
        Scene {
            mood,
            draft: 0,
            idle: Duration::ZERO,
            host: HOST,
            pill: PILL,
        }
    }

    #[test]
    fn it_reaches_the_pill_then_both_move_together_within_the_card() {
        let mut pet = Pet::default();
        let scene = scene(Mood::Working);
        let target = touch(HOST, PILL);
        let mut pushed = 0;
        for _ in 0..2000 {
            pet.tick(&scene);
            assert!(pet.look.x >= 0);
            assert!(pet.look.pill.abs() <= reach(HOST, PILL));
            if matches!(pet.look.act, Act::Push(_)) {
                assert_eq!(pet.look.x, target + pet.look.pill);
                pushed += 1;
            }
        }
        assert!(pushed > 1500);
    }

    #[test]
    fn a_walk_stays_on_the_right_part_of_the_card_and_includes_rests() {
        let mut pet = Pet::default();
        let scene = scene(Mood::Idle);
        let mut rested = false;
        let mut furthest = 0;
        for _ in 0..4000 {
            assert!(pet.tick(&scene) >= Duration::from_millis(80));
            assert!(pet.look.x >= 0);
            furthest = furthest.max(pet.look.x);
            rested |= pet.look.pose == Pose::Rest;
        }
        assert!(rested);
        assert!(furthest > 10 && furthest as f32 * STEP + HOME + WIDTH <= HOST * 0.4);
    }

    #[test]
    fn deep_sleep_stops_changing_so_an_idle_window_is_not_redrawn() {
        let mut pet = Pet::default();
        let mut scene = scene(Mood::Idle);
        scene.idle = SLEEP_AFTER;
        pet.tick(&scene);
        assert_eq!((pet.look.act, pet.look.pose), (Act::Sleep, Pose::Rest));
        scene.idle = DEEP_SLEEP;
        pet.tick(&scene);
        let still = pet.look;
        for _ in 0..8 {
            pet.tick(&scene);
            assert_eq!(pet.look, still);
        }
    }

    #[test]
    fn a_card_too_narrow_to_move_in_never_sends_it_off_the_edge() {
        let mut pet = Pet::default();
        for host in [0., 60., 150., 220.] {
            for mood in [Mood::Idle, Mood::Working, Mood::Asking] {
                let mut scene = scene(mood);
                scene.host = host;
                for _ in 0..200 {
                    pet.tick(&scene);
                }
                assert!(pet.look.pill.abs() <= PUSH);
                assert!(pet.look.x as f32 * STEP <= host.max(WIDTH));
            }
        }
    }

    #[test]
    fn helpers_only_stand_where_there_is_room_behind() {
        assert_eq!(crew(0, 100), 0);
        assert_eq!(crew(9, 100), CREW);
        assert_eq!(crew(2, 100), 2);
        assert_eq!(crew(3, 0), 1);
    }
}
