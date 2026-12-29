//! 小宠物什么时候走、坐、睡、跳，以及推拉状态胶囊的动作。移植自 Red Code 的 `composer_pet.rs`。
//!
//! 这里不涉及绘制：界面层给出当前时间与尺寸，得到这一帧的位置、倾角与姿势，再按
//! [`Motion::next_wake`] 安排下一帧，静止时不重绘。时间单位为毫秒，位置单位为像素。

/// 会话给小宠物的状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mood {
    #[default]
    Idle,
    /// 等你回答。
    Asking,
    Working,
}

/// 精灵图的姿势。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pose {
    Stand,
    Step,
    Blink,
    Rest,
    Wave,
    Sit,
}

/// 尺寸：轨道（输入框顶边）宽度，以及胶囊未移动时在轨道里的左右边界。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Track {
    pub(super) width: f32,
    pub(super) pill: Option<(f32, f32)>,
}

/// 这一帧怎么画。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Frame {
    /// 身体中心在轨道里的位置（0–100）。
    pub(super) pos_pct: f32,
    /// 推拉胶囊时用像素位置，跟得更紧。
    pub(super) center_px: Option<f32>,
    /// 绕底边中点旋转的角度，负值为向左倾。
    pub(super) lean_deg: f32,
    /// 离地高度（向上为正）与横、纵缩放，用于跳跃和睡觉时的起伏。
    pub(super) lift_px: f32,
    pub(super) scale: (f32, f32),
    pub(super) opacity: f32,
    pub(super) pose: Pose,
    pub(super) walking: bool,
    /// 从胶囊背后经过。
    pub(super) behind_pill: bool,
    /// 只画轨道里的这一段：钻到胶囊背后时，露在下面的腿不画。
    pub(super) clip: Option<(f32, f32)>,
    pub(super) pill_offset_px: f32,
    /// 点击星光的进度（0–1）。
    pub(super) spark: Option<f32>,
    /// 哼歌音符与睡觉 Z 的循环进度（0–1）。
    pub(super) note: Option<f32>,
    pub(super) zzz: Option<(f32, f32)>,
    /// 等你回答时头边问号的循环进度。
    pub(super) ask: Option<f32>,
}

impl Frame {
    /// 不走动时，只按处境换样子。
    pub(super) fn still(mood: Mood) -> Self {
        Self {
            pos_pct: 88.0,
            center_px: None,
            lean_deg: 0.0,
            lift_px: 0.0,
            scale: (1.0, 1.0),
            opacity: 1.0,
            pose: if mood == Mood::Asking {
                Pose::Wave
            } else {
                Pose::Stand
            },
            walking: false,
            behind_pill: false,
            clip: None,
            pill_offset_px: 0.0,
            spark: None,
            note: None,
            zzz: None,
            ask: (mood == Mood::Asking).then_some(0.0),
        }
    }
}

pub(super) const WIDTH: f32 = 32.0;
const HALF: f32 = WIDTH / 2.0;

const CLICK_BURST_MS: f64 = 600.0;
const SPARK_MS: f64 = 580.0;
const SLEEP_AFTER_MS: f64 = 60_000.0;
const SING_LINGER_MS: f64 = 2_200.0;
const BLINK_MS: f64 = 160.0;
/// 站在原地忙碌时换腿的间隔。
const MARCH_MS: f64 = 220.0;
/// 招手换手的周期。
const WAVE_MS: f64 = 840.0;
/// 睡熟后不再起伏，空闲的窗口不必一直重画。
const DEEP_SLEEP_MS: f64 = 60_000.0;

/// 走这么远换一次腿：正好是精灵图的一格，脚下不打滑。
const STRIDE: f32 = 2.0;
/// 赶去推胶囊时一步两格。
const RUSH_STRIDE: f32 = 4.0;
/// 走动时头尾加速、减速的时间，中间匀速。
const WALK_RAMP_MS: f64 = 240.0;

const JUMP_PX: f32 = 7.0;
/// 哼歌时左右摇摆的幅度与周期。
const SWAY_DEG: f32 = 5.0;
const SWAY_MS: f64 = 1_200.0;
/// 倾角每秒最多变多少度：换动作时身体转过去，不会一帧弹过去。
const LEAN_SPEED: f32 = 130.0;

const TUG_APPROACH_SPEED: f32 = 50.0;
/// 完全被胶囊挡住时看不见，快步穿过去。
const TUG_HIDDEN_SPEED: f32 = 220.0;
/// 胶囊出现时正好盖住它：随胶囊淡入而淡出的时长。
const TUG_FADE_SEC: f32 = 0.18;
/// 胶囊两端是圆角，边缘以内这么宽仍看得到后面。
const TUG_TUCK: f32 = 8.0;
const TUG_SPEED: f32 = 12.5;
const TUG_TRAVEL: f32 = 44.0;
/// 贴上胶囊后站稳再使劲。
const TUG_SETTLE_SEC: f32 = 0.4;
/// 推到头停多久、中途喘口气多久（秒，随机）。
const TUG_HOLD_SEC: (f64, f64) = (0.6, 1.2);
const TUG_BREATH_SEC: (f64, f64) = (0.6, 1.5);
/// 每迈一步有多大机会停下来喘口气。
const TUG_BREATH_CHANCE: f32 = 0.02;
const PUSH_LEAN: f32 = -8.0;
const STRAIN_LEAN: f32 = -10.5;
const PULL_LEAN: f32 = 5.5;
/// 喘气时站直一些。
const BREATH_LEAN: f32 = 0.4;
const CONTACT_OVERLAP: f32 = 1.0;

fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// 走了全程的多少（0–1）：头尾缓起缓停，中间匀速。
fn cruise(elapsed: f64, total: f64) -> f32 {
    let t = elapsed.clamp(0.0, total);
    let ramp = WALK_RAMP_MS.min(total / 2.0);
    let speed = 1.0 / (total - ramp);
    let done = if t < ramp {
        speed * t * t / (2.0 * ramp)
    } else if t > total - ramp {
        let left = total - t;
        1.0 - speed * left * left / (2.0 * ramp)
    } else {
        speed * (t - ramp / 2.0)
    };
    done as f32
}

/// 关键帧之间线性插值；`frames` 为（进度, 值），按进度升序。
fn keyframes<const N: usize>(t: f32, frames: [(f32, (f32, f32)); N]) -> (f32, f32) {
    let mut previous = frames[0];
    for frame in frames {
        if t <= frame.0 {
            let span = (frame.0 - previous.0).max(1e-6);
            let u = smoothstep((t - previous.0) / span);
            let mix = |a: f32, b: f32| a + (b - a) * u;
            return (mix(previous.1.0, frame.1.0), mix(previous.1.1, frame.1.1));
        }
        previous = frame;
    }
    previous.1
}

/// 踱步的范围与速度。
struct Stroll {
    min_pct: f32,
    max_pct: f32,
    min_step: f32,
    max_step: f32,
    speed: f32,
}

/// 走完之后做什么。
#[derive(Clone, Copy, Debug, PartialEq)]
enum After {
    Patrol,
    Work,
    Click,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Stand,
    Walk {
        from: f32,
        to: f32,
        start: f64,
        ms: f64,
        after: After,
    },
    /// 坐着哼歌；`until` 为空时等下一次踱步再起身。
    Sit {
        until: Option<f64>,
        typing: bool,
    },
    Sleep,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Burst {
    start: f64,
    jump: bool,
    /// 点击触发的跳跃结束后接着走两步。
    walk: bool,
}

/// 贴着胶囊时在做什么；数字是还要停多久（秒）。
#[derive(Clone, Copy, Debug, PartialEq)]
enum Haul {
    /// 刚贴上、或中途喘口气。
    Breathe(f32),
    Move,
    /// 推（拉）到头，停一会儿再换方向。
    Hold(f32),
}

#[derive(Clone, Copy, Debug)]
struct Tug {
    arrived: bool,
    center: Option<f32>,
    width: f32,
    haul: Haul,
    /// 往左推还是往右拉。
    pulling: bool,
    offset: f32,
    behind: bool,
    /// 完全被挡住有多久（秒）。
    hidden: f32,
    opacity: f32,
    clip: Option<(f32, f32)>,
    last: Option<f64>,
}

impl Tug {
    /// 身体该倾多少：往左推时前倾，往右拉时后仰，顶到左端时再压深一点。
    fn lean(&self) -> f32 {
        let lean = if self.pulling { PULL_LEAN } else { PUSH_LEAN };
        match self.haul {
            _ if !self.arrived => 0.0,
            Haul::Breathe(_) => lean * BREATH_LEAN,
            Haul::Hold(_) if !self.pulling => STRAIN_LEAN,
            _ => lean,
        }
    }
}

pub(super) struct Motion {
    mood: Mood,
    act: Act,
    pos: f32,
    burst: Option<Burst>,
    last_jump: bool,
    spark_at: Option<f64>,
    hovered: bool,
    patrol_at: Option<f64>,
    last_activity: f64,
    act_since: f64,
    blink_at: f64,
    tugging: bool,
    tug: Option<Tug>,
    /// 走动时换腿：`walked` 是上次换腿之后走了多远。
    step: bool,
    walked: f32,
    walk_from: f32,
    step_at: f64,
    /// 画出来的倾角，向目标转过去。
    lean: f32,
    lean_at: f64,
    leaning: bool,
    rng: u64,
    ready: bool,
}

impl Motion {
    pub(super) fn new(seed: u64) -> Self {
        Self {
            mood: Mood::Idle,
            act: Act::Stand,
            pos: 88.0,
            burst: None,
            last_jump: false,
            spark_at: None,
            hovered: false,
            patrol_at: None,
            last_activity: 0.0,
            act_since: 0.0,
            blink_at: 0.0,
            tugging: false,
            tug: None,
            step: false,
            walked: 0.0,
            walk_from: 0.0,
            step_at: 0.0,
            lean: 0.0,
            lean_at: 0.0,
            leaning: false,
            rng: seed | 1,
            ready: false,
        }
    }

    fn random(&mut self) -> f32 {
        // xorshift64*：只用来挑动作，不需要更好的随机性。
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
    }

    fn between(&mut self, min: f64, max: f64) -> f64 {
        min + f64::from(self.random()) * (max - min)
    }

    /// 走了 `moved` 像素，够一步就换腿；返回是否换了。
    fn pace(&mut self, moved: f32, stride: f32) -> bool {
        self.walked += moved.abs();
        if self.walked < stride {
            return false;
        }
        self.walked %= stride;
        self.step = !self.step;
        true
    }

    fn set_act(&mut self, act: Act, now: f64) {
        self.act = act;
        self.act_since = now;
    }

    /// 走到一半时停在当前位置。
    fn halt(&mut self, now: f64) {
        self.pos = self.live_pos(now);
        if matches!(self.act, Act::Walk { .. }) {
            self.set_act(Act::Stand, now);
        }
    }

    fn live_pos(&self, now: f64) -> f32 {
        match self.act {
            Act::Walk {
                from,
                to,
                start,
                ms,
                ..
            } => from + (to - from) * cruise(now - start, ms),
            _ => self.pos,
        }
    }

    /// 会话状态与是否显示胶囊；每次渲染都可以调用，没有变化时不做事。
    pub(super) fn set_mood(&mut self, mood: Mood, tugging: bool, now: f64) {
        if self.ready && mood == self.mood && tugging == self.tugging {
            return;
        }
        let changed = !self.ready || mood != self.mood;
        self.mood = mood;
        if tugging && !self.tugging {
            let pos = self.live_pos(now);
            self.pos = pos;
            self.burst = None;
            self.set_act(Act::Stand, now);
            self.tug = Some(Tug {
                arrived: false,
                center: None,
                width: 0.0,
                haul: Haul::Breathe(TUG_SETTLE_SEC),
                pulling: false,
                offset: 0.0,
                behind: false,
                hidden: 0.0,
                opacity: 1.0,
                clip: None,
                last: None,
            });
            self.walked = 0.0;
        } else if !tugging && self.tugging {
            // 胶囊消失：留在原地恢复闲逛。
            self.tug = None;
            self.step = false;
            self.set_act(Act::Stand, now);
        }
        self.tugging = tugging;
        if !self.ready {
            self.blink_at = now + self.between(2_500.0, 6_500.0);
        }
        self.ready = true;
        self.last_activity = now;
        if changed && !tugging && mood != Mood::Idle {
            self.halt(now);
            self.set_act(Act::Stand, now);
        }
        self.patrol_at = match mood {
            _ if tugging => None,
            Mood::Working => Some(now + 600.0),
            Mood::Idle => Some(now + self.between(3_500.0, 6_000.0)),
            Mood::Asking => None,
        };
    }

    /// 正在打字：坐下哼歌；睡着时先跳一下醒来。
    pub(super) fn typed(&mut self, now: f64) {
        self.last_activity = now;
        if self.tugging || self.mood != Mood::Idle || self.burst.is_some_and(|b| b.walk) {
            return;
        }
        let clicked_walk = matches!(
            self.act,
            Act::Walk {
                after: After::Click,
                ..
            }
        );
        if clicked_walk {
            return;
        }
        let asleep = self.act == Act::Sleep;
        self.halt(now);
        self.patrol_at = None;
        if asleep {
            self.burst = Some(Burst {
                start: now,
                jump: true,
                walk: false,
            });
        }
        let until = Some(now + SING_LINGER_MS + if asleep { CLICK_BURST_MS } else { 0.0 });
        if let Act::Sit {
            until: old,
            typing: true,
        } = &mut self.act
        {
            // 连续打字时只延后起身时间，不打断摇摆。
            *old = until;
        } else {
            self.set_act(
                Act::Sit {
                    until,
                    typing: true,
                },
                now,
            );
        }
    }

    /// 点击：跳一下（与挥手交替）、冒星光，落地后走两步。
    pub(super) fn click(&mut self, now: f64) {
        self.last_activity = now;
        self.spark_at = Some(now);
        if self.tugging {
            return;
        }
        self.halt(now);
        self.patrol_at = None;
        self.set_act(Act::Stand, now);
        self.last_jump = !self.last_jump;
        self.burst = Some(Burst {
            start: now,
            jump: self.last_jump,
            walk: true,
        });
    }

    /// 做完一轮，或打碎胶囊：原地跳一下。
    pub(super) fn cheer(&mut self, now: f64) {
        if self.tugging {
            return;
        }
        self.last_activity = now;
        self.halt(now);
        self.set_act(Act::Stand, now);
        self.burst = Some(Burst {
            start: now,
            jump: true,
            walk: false,
        });
    }

    /// 鼠标移入时唤醒睡着的小宠物。
    pub(super) fn hover(&mut self, on: bool, now: f64) {
        self.hovered = on;
        if on && self.act == Act::Sleep && !self.tugging {
            self.set_act(Act::Stand, now);
            self.typed(now);
        }
    }

    fn stroll(&mut self, now: f64, width: f32, plan: Stroll, after: After) {
        let span = plan.max_pct - plan.min_pct;
        let current = self.pos.clamp(plan.min_pct, plan.max_pct);
        // 宽度未知（还没画过第一帧）时按常见宽度估算。
        let width = if width > 0.0 { width } else { 700.0 };
        let min_step = (plan.min_step / width * 100.0).min(span);
        let max_step = (plan.max_step / width * 100.0).clamp(min_step, span);
        let right = if current <= plan.min_pct + min_step * 0.6 {
            true
        } else if current >= plan.max_pct - min_step * 0.6 {
            false
        } else {
            self.random() < 0.5
        };
        let step = min_step + self.random() * (max_step - min_step);
        let mut to = if right {
            current + step
        } else {
            current - step
        };
        if to > plan.max_pct {
            to = current - step;
        }
        if to < plan.min_pct {
            to = current + step;
        }
        let to = to.clamp(plan.min_pct, plan.max_pct);
        let distance = (to - self.pos).abs() / 100.0 * width;
        let ms = f64::from(distance / plan.speed) * 1000.0 + WALK_RAMP_MS;
        // 先迈出一条腿再动身。
        self.step = true;
        self.walked = 0.0;
        self.walk_from = self.pos;
        self.set_act(
            Act::Walk {
                from: self.pos,
                to,
                start: now,
                ms,
                after,
            },
            now,
        );
    }

    fn work_stroll(&mut self, now: f64, width: f32) {
        // 工作中只在右侧走动，不挡住居中的胶囊。
        let plan = Stroll {
            min_pct: 68.0,
            max_pct: 92.0,
            min_step: 36.0,
            max_step: 84.0,
            speed: 20.0,
        };
        self.stroll(now, width, plan, After::Work);
    }

    /// 推进到 `now` 并给出这一帧。
    pub(super) fn tick(&mut self, now: f64, track: Track) -> Frame {
        if self.tugging {
            self.tick_tug(now, track);
        } else {
            self.tick_free(now, track.width);
        }
        let mut frame = self.frame(now);
        // 隔了很久才画下一帧时也只转一小步，接着逐帧转完。
        let dt = (now - self.lean_at).clamp(0.0, 50.0) as f32 / 1000.0;
        self.lean_at = now;
        let (rest, most) = (frame.lean_deg - self.lean, LEAN_SPEED * dt);
        self.leaning = rest.abs() > most;
        self.lean = if self.leaning {
            self.lean + most.copysign(rest)
        } else {
            frame.lean_deg
        };
        frame.lean_deg = self.lean;
        frame
    }

    fn tick_free(&mut self, now: f64, width: f32) {
        if let Some(burst) = self.burst
            && now - burst.start >= CLICK_BURST_MS
        {
            self.burst = None;
            if burst.walk {
                let busy = self.mood == Mood::Working;
                let plan = Stroll {
                    min_pct: if busy { 68.0 } else { 14.0 },
                    max_pct: if busy { 92.0 } else { 90.0 },
                    min_step: 48.0,
                    max_step: 120.0,
                    speed: 20.0,
                };
                self.stroll(now, width, plan, After::Click);
            }
        }
        match self.act {
            Act::Walk {
                to,
                start,
                ms,
                after,
                ..
            } if now - start >= ms => {
                self.pos = to;
                self.step = false;
                self.set_act(Act::Stand, now);
                let busy = self.mood == Mood::Working;
                let wait = if after == After::Work || busy {
                    self.between(4_000.0, 7_000.0)
                } else {
                    if after == After::Patrol && self.random() < 0.35 {
                        self.set_act(
                            Act::Sit {
                                until: None,
                                typing: false,
                            },
                            now,
                        );
                    }
                    self.between(6_000.0, 12_000.0)
                };
                self.patrol_at = Some(now + wait);
            }
            Act::Sit {
                until: Some(until),
                typing,
            } if now >= until => {
                self.set_act(Act::Stand, now);
                let wait = if typing {
                    5_000.0
                } else {
                    self.between(5_000.0, 9_000.0)
                };
                self.patrol_at = Some(now + wait);
            }
            _ => {}
        }
        if self.can_doze() && now - self.last_activity >= SLEEP_AFTER_MS {
            self.patrol_at = None;
            self.set_act(Act::Sleep, now);
        }
        let free = self.burst.is_none()
            && !matches!(self.act, Act::Walk { .. } | Act::Sleep)
            && !matches!(self.act, Act::Sit { typing: true, .. });
        if free && self.patrol_at.is_some_and(|at| now >= at) {
            self.patrol_at = None;
            if self.mood == Mood::Working {
                self.work_stroll(now, width);
            } else if self.random() < 0.6 {
                let plan = Stroll {
                    min_pct: 14.0,
                    max_pct: 90.0,
                    min_step: 36.0,
                    max_step: 84.0,
                    speed: 10.0,
                };
                self.stroll(now, width, plan, After::Patrol);
            } else {
                let until = Some(now + self.between(5_500.0, 9_000.0));
                self.set_act(
                    Act::Sit {
                        until,
                        typing: false,
                    },
                    now,
                );
            }
        }
        if matches!(self.act, Act::Walk { .. }) {
            let (from, to) = (self.walk_from, self.live_pos(now));
            let width = if width > 0.0 { width } else { 700.0 };
            self.pace((to - from) / 100.0 * width, STRIDE);
            self.walk_from = to;
            self.step_at = now;
        } else if self.marching() {
            while now - self.step_at >= MARCH_MS {
                self.step = !self.step;
                self.step_at += MARCH_MS;
            }
        } else {
            self.step = false;
            self.step_at = now;
        }
        if now >= self.blink_at + BLINK_MS {
            self.blink_at = now + self.between(2_500.0, 6_500.0);
        }
    }

    /// 一分钟没有动静就趴下睡觉。
    fn can_doze(&self) -> bool {
        self.mood == Mood::Idle
            && self.burst.is_none()
            && !matches!(
                self.act,
                Act::Walk { .. } | Act::Sleep | Act::Sit { typing: true, .. }
            )
    }

    /// 忙碌但没有胶囊可推：原地踏步。
    fn marching(&self) -> bool {
        self.burst.is_none() && self.mood == Mood::Working
    }

    /// 贴着胶囊推拉 `dt` 秒：推到左端 → 停 → 拉到右端 → 停……偶尔中途喘口气，每一轮都不一样。
    /// 从当前位置接着算，胶囊宽度变化时不会跳。`left`、`right` 为胶囊向两侧最多能移动的距离。
    fn haul(&mut self, tug: &mut Tug, dt: f32, left: f32, right: f32) {
        let left = left.clamp(0.0, TUG_TRAVEL);
        let right = right.clamp(0.0, TUG_TRAVEL);
        tug.offset = tug.offset.clamp(-left, right);
        tug.haul = match tug.haul {
            Haul::Breathe(rest) if rest > dt => Haul::Breathe(rest - dt),
            Haul::Hold(rest) if rest > dt => Haul::Hold(rest - dt),
            Haul::Hold(_) => {
                tug.pulling = !tug.pulling;
                Haul::Move
            }
            Haul::Breathe(_) => Haul::Move,
            // 没有地方可推：贴着使劲。
            Haul::Move if left + right <= 0.0 => Haul::Move,
            Haul::Move => {
                let end = if tug.pulling { right } else { -left };
                let (gap, step) = (end - tug.offset, TUG_SPEED * dt);
                if gap.abs() <= step {
                    tug.offset = end;
                    Haul::Hold(self.between(TUG_HOLD_SEC.0, TUG_HOLD_SEC.1) as f32)
                } else {
                    tug.offset += step.copysign(gap);
                    if self.pace(step, STRIDE)
                        && gap.abs() > STRIDE * 4.0
                        && self.random() < TUG_BREATH_CHANCE
                    {
                        Haul::Breathe(self.between(TUG_BREATH_SEC.0, TUG_BREATH_SEC.1) as f32)
                    } else {
                        Haul::Move
                    }
                }
            }
        };
        if tug.haul != Haul::Move || left + right <= 0.0 {
            self.step = false;
            self.walked = 0.0;
        }
    }

    fn tick_tug(&mut self, now: f64, track: Track) {
        let pos = self.pos;
        let Some(mut tug) = self.tug else { return };
        let Some((pill_left, pill_right)) = track.pill.filter(|_| track.width > 0.0) else {
            // 还不知道尺寸：等下一帧。
            tug.last = None;
            self.tug = Some(tug);
            return;
        };
        let mut center = match tug.center {
            None => pos / 100.0 * track.width,
            // 窗口宽度变化时按比例换算。
            Some(c) if tug.width > 0.0 && (track.width - tug.width).abs() > 0.5 => {
                c * track.width / tug.width
            }
            Some(c) => c,
        };
        tug.width = track.width;
        let dt = tug
            .last
            .map_or(0.0, |last| ((now - last) / 1000.0).clamp(0.0, 0.05) as f32);
        tug.last = Some(now);
        let anchor = pill_right + HALF - CONTACT_OVERLAP;
        let was_arrived = tug.arrived;
        if !tug.arrived {
            let delta = anchor - center;
            // 看不见的时候（上一帧已完全挡住）快步穿过去。
            let speed = if tug.opacity <= 0.0 {
                TUG_HIDDEN_SPEED
            } else {
                TUG_APPROACH_SPEED
            };
            let step = dt * speed;
            if delta.abs() <= step.max(0.5) {
                tug.arrived = true;
                self.step = false;
                self.walked = 0.0;
                center = anchor;
            } else {
                center += delta.signum() * step;
                self.pace(step, RUSH_STRIDE);
                tug.behind = center < anchor - 6.0;
            }
            let (body_left, body_right) = (center - HALF, center + HALF);
            tug.opacity = 1.0;
            tug.clip = None;
            if body_left >= pill_left && body_right <= pill_right {
                tug.hidden += dt;
                tug.opacity = 1.0 - smoothstep(tug.hidden / TUG_FADE_SEC);
            } else if body_left < pill_left && body_right > pill_left {
                // 从左边钻进去：进去之前已经一点点挡住，不用再淡出。
                tug.clip = Some((f32::MIN, pill_left + TUG_TUCK));
                tug.hidden = TUG_FADE_SEC;
            } else if body_left < pill_right && body_right > pill_right {
                tug.clip = Some((pill_right - TUG_TUCK, f32::MAX));
            }
        }
        if tug.arrived {
            // 向右拉时身体在胶囊右侧，不能超出输入框。
            let right = track.width - 4.0 - (pill_right + WIDTH - CONTACT_OVERLAP);
            let dt = if was_arrived { dt } else { 0.0 };
            self.haul(&mut tug, dt, pill_left - 4.0, right);
            tug.behind = false;
            tug.opacity = 1.0;
            tug.clip = None;
            center = anchor + tug.offset;
        }
        tug.center = Some(center);
        self.tug = Some(tug);
        self.pos = (center / track.width * 100.0).clamp(4.0, 96.0);
    }

    fn frame(&self, now: f64) -> Frame {
        let mut out = Frame {
            pos_pct: self.live_pos(now),
            walking: matches!(self.act, Act::Walk { .. }),
            spark: self
                .spark_at
                .map(|at| ((now - at) / SPARK_MS) as f32)
                .filter(|t| (0.0..1.0).contains(t)),
            ..Frame::still(Mood::Idle)
        };
        let stepped = if self.step { Pose::Step } else { Pose::Stand };
        if let Some(tug) = &self.tug {
            out.center_px = tug.center;
            out.lean_deg = tug.lean();
            out.pill_offset_px = tug.offset;
            out.behind_pill = tug.behind;
            out.opacity = tug.opacity;
            out.clip = tug.clip;
            out.walking = !tug.arrived;
            out.pose = stepped;
            return out;
        }
        if let Some(burst) = self.burst {
            out.pose = Pose::Wave;
            if burst.jump {
                let t = ((now - burst.start) / CLICK_BURST_MS) as f32;
                // 蹲下蓄力，按抛物线起落，落地压一下。
                let air = ((t - 0.2) / 0.5).clamp(0.0, 1.0);
                out.lift_px = JUMP_PX * 4.0 * air * (1.0 - air);
                out.scale = keyframes(
                    t,
                    [
                        (0.0, (1.0, 1.0)),
                        (0.15, (1.07, 0.9)),
                        (0.3, (0.96, 1.06)),
                        (0.45, (1.0, 1.0)),
                        (0.7, (0.98, 1.03)),
                        (0.8, (1.06, 0.92)),
                        (1.0, (1.0, 1.0)),
                    ],
                );
            }
            return out;
        }
        let since = match self.act {
            Act::Sleep => (now - self.act_since).min(DEEP_SLEEP_MS),
            _ => now - self.act_since,
        };
        let cycle = |ms: f64| (since / ms).fract() as f32;
        match self.act {
            Act::Walk { .. } => out.pose = stepped,
            Act::Sleep => {
                out.pose = Pose::Rest;
                let breath = 0.5 - 0.5 * (cycle(3_600.0) * std::f32::consts::TAU).cos();
                out.scale = (1.0, 0.95 - 0.05 * breath);
                // 第二个 Z 晚 1.1 秒出现。
                out.zzz = Some((cycle(2_400.0), ((since - 1_100.0) / 2_400.0).fract() as f32));
            }
            _ if self.mood == Mood::Asking => {
                out.pose = if cycle(WAVE_MS) < 0.5 {
                    Pose::Wave
                } else {
                    Pose::Stand
                };
                out.ask = Some(cycle(900.0));
            }
            _ if self.mood == Mood::Working => {
                out.pose = stepped;
                if self.step {
                    out.lift_px = 1.0;
                }
            }
            Act::Sit { .. } => {
                out.pose = Pose::Sit;
                // 以底边中点左右摇摆，从正中开始。
                out.lean_deg = SWAY_DEG * (cycle(SWAY_MS) * std::f32::consts::TAU).sin();
                out.note = Some(cycle(1_800.0));
            }
            Act::Stand if self.hovered => out.pose = Pose::Sit,
            Act::Stand => {
                if (self.blink_at..self.blink_at + BLINK_MS).contains(&now) {
                    out.pose = Pose::Blink;
                }
            }
        }
        out
    }

    /// 距下一次画面变化的毫秒数。
    pub(super) fn next_wake(&self, now: f64) -> f64 {
        if self.tug.is_some() {
            return 33.0;
        }
        if self.leaning
            || self.burst.is_some()
            || self.spark_at.is_some_and(|at| now - at < SPARK_MS)
        {
            return 16.0;
        }
        match self.act {
            Act::Walk { .. } => return 33.0,
            Act::Sit { .. } if self.mood == Mood::Idle => return 33.0,
            Act::Sleep if now - self.act_since < DEEP_SLEEP_MS => return 33.0,
            Act::Sleep => return 60_000.0,
            _ => {}
        }
        if self.mood == Mood::Asking {
            return 33.0;
        }
        let mut next = f64::MAX;
        if self.marching() {
            next = next.min(self.step_at + MARCH_MS - now);
        }
        if let Some(at) = self.patrol_at {
            next = next.min(at - now);
        }
        if self.mood == Mood::Idle {
            next = next.min(if now < self.blink_at {
                self.blink_at - now
            } else {
                self.blink_at + BLINK_MS - now
            });
            if self.can_doze() {
                next = next.min(self.last_activity + SLEEP_AFTER_MS - now);
            }
        }
        next.clamp(16.0, 60_000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: Track = Track {
        width: 700.0,
        pill: None,
    };

    /// 按 `next_wake` 推进 `ms` 毫秒，返回每一帧。
    fn run(pet: &mut Motion, now: &mut f64, ms: f64, track: Track) -> Vec<Frame> {
        let end = *now + ms;
        let mut frames = Vec::new();
        while *now < end {
            frames.push(pet.tick(*now, track));
            *now += pet.next_wake(*now).min(end - *now).max(1.0);
        }
        frames
    }

    fn idle() -> (Motion, f64) {
        let mut pet = Motion::new(7);
        pet.set_mood(Mood::Idle, false, 0.0);
        (pet, 0.0)
    }

    #[test]
    fn wanders_both_ways_then_falls_asleep() {
        let (mut left, mut right, mut sat) = (false, false, false);
        for seed in 1..12 {
            let mut pet = Motion::new(seed * 7919);
            pet.set_mood(Mood::Idle, false, 0.0);
            let mut now = 0.0;
            let mut last = 88.0;
            for frame in run(&mut pet, &mut now, 59_000.0, WIDE) {
                assert!((14.0..=90.0).contains(&frame.pos_pct), "{frame:?}");
                left |= frame.walking && frame.pos_pct < last;
                right |= frame.walking && frame.pos_pct > last;
                last = frame.pos_pct;
                sat |= frame.pose == Pose::Sit && frame.note.is_some();
            }
            // 走动中不会睡，走完再睡。
            let last = *run(&mut pet, &mut now, 20_000.0, WIDE).last().unwrap();
            assert_eq!(last.pose, Pose::Rest);
            assert!(last.zzz.is_some());
        }
        assert!(left && right && sat);
    }

    #[test]
    fn click_jumps_sparkles_and_walks() {
        let (mut pet, mut now) = idle();
        let start = pet.tick(now, WIDE).pos_pct;
        pet.click(now);
        let jump = run(&mut pet, &mut now, 590.0, WIDE);
        assert!(jump.iter().any(|f| f.lift_px > 5.0));
        assert!(jump.iter().any(|f| f.spark.is_some()));
        assert!(
            jump.iter()
                .all(|f| f.pose == Pose::Wave && f.pos_pct == start)
        );
        let walk = run(&mut pet, &mut now, 1_500.0, WIDE);
        assert!(walk.iter().any(|f| f.walking) && walk.iter().any(|f| f.pose == Pose::Step));
        assert_ne!(walk.last().unwrap().pos_pct, start);
        // 第二次点击换成挥手，不跳。
        pet.click(now);
        assert!(
            run(&mut pet, &mut now, 590.0, WIDE)
                .iter()
                .all(|f| f.lift_px == 0.0)
        );
    }

    #[test]
    fn typing_sings_and_wakes_a_sleeper() {
        let (mut pet, mut now) = idle();
        run(&mut pet, &mut now, 90_000.0, WIDE);
        assert_eq!(pet.tick(now, WIDE).pose, Pose::Rest);
        pet.typed(now);
        assert_eq!(pet.tick(now + 1.0, WIDE).pose, Pose::Wave);
        now += 700.0;
        let singing = pet.tick(now, WIDE);
        assert_eq!(singing.pose, Pose::Sit);
        assert!(singing.lean_deg != 0.0 && singing.note.is_some());
        now += 2_300.0;
        assert_ne!(pet.tick(now, WIDE).pose, Pose::Sit);
    }

    #[test]
    fn slips_out_from_behind_the_pill_without_loose_legs() {
        let track = Track {
            width: 700.0,
            pill: Some((250.0, 450.0)),
        };
        // 胶囊正好出现在它上面（50%），以及从左边走过来（20%）。
        for start in [50.0, 20.0] {
            let mut pet = Motion::new(7);
            pet.pos = start;
            pet.set_mood(Mood::Working, true, 0.0);
            let mut now = 0.0;
            let frames = run(&mut pet, &mut now, 6_000.0, track);
            let covered = |f: &Frame| {
                let c = f.center_px.unwrap();
                f.walking && c - HALF >= 250.0 && c + HALF <= 450.0
            };
            let hidden: Vec<_> = frames.iter().filter(|f| covered(f)).collect();
            // 除了刚出现时的淡出，被挡住期间完全不画。
            let visible = hidden.iter().filter(|f| f.opacity > 0.0).count();
            assert!(visible <= 8, "{start}: {visible}");
            // 从右边探出时只画探出来的部分。
            let emerging = frames
                .iter()
                .find(|f| f.behind_pill && f.center_px.unwrap() + HALF > 452.0)
                .unwrap();
            assert_eq!(emerging.clip, Some((442.0, f32::MAX)));
            assert_eq!(emerging.opacity, 1.0);
            // 贴上之后完整显示。
            let last = frames.last().unwrap();
            assert!(!last.walking && last.clip.is_none() && last.opacity == 1.0);
        }
        // 被盖住时两秒内就能站到右边。
        let mut pet = Motion::new(7);
        pet.pos = 50.0;
        pet.set_mood(Mood::Working, true, 0.0);
        let mut now = 0.0;
        assert!(
            !run(&mut pet, &mut now, 2_000.0, track)
                .last()
                .unwrap()
                .walking
        );
    }

    #[test]
    fn walks_to_the_pill_then_pushes_and_pulls_it() {
        let (mut pet, mut now) = idle();
        pet.tick(now, WIDE);
        let track = Track {
            width: 700.0,
            pill: Some((250.0, 450.0)),
        };
        pet.set_mood(Mood::Working, true, now);
        let frames = run(&mut pet, &mut now, 40_000.0, track);
        // 从右侧（88%）走到胶囊右端，期间胶囊不动。
        assert!(frames[0].center_px.unwrap() > 600.0 && frames[0].pill_offset_px == 0.0);
        let min = frames.iter().map(|f| f.pill_offset_px).fold(0.0, f32::min);
        let max = frames.iter().map(|f| f.pill_offset_px).fold(0.0, f32::max);
        assert!(
            (min + 44.0).abs() < 0.5 && (max - 44.0).abs() < 0.5,
            "{min} {max}"
        );
        for pair in frames.windows(2) {
            // 始终贴着胶囊，不跳动。
            assert!((pair[1].center_px.unwrap() - pair[0].center_px.unwrap()).abs() < 3.0);
            if pair[1].pill_offset_px != 0.0 {
                let gap = pair[1].center_px.unwrap() - 465.0 - pair[1].pill_offset_px;
                assert!(gap.abs() < 0.01);
            }
        }
        // 向左推时前倾，向右拉时后仰。
        assert!(
            frames
                .windows(2)
                .any(|p| p[1].pill_offset_px < p[0].pill_offset_px && p[1].lean_deg == PUSH_LEAN)
        );
        assert!(
            frames
                .windows(2)
                .any(|p| p[1].pill_offset_px > p[0].pill_offset_px && p[1].lean_deg == PULL_LEAN)
        );
        // 结束后留在原地。
        let last = frames.last().unwrap().center_px.unwrap() / 7.0;
        pet.set_mood(Mood::Idle, false, now);
        let after = pet.tick(now, WIDE);
        assert!((after.pos_pct - last).abs() < 0.5 && after.pill_offset_px == 0.0);
    }

    #[test]
    fn narrow_track_keeps_the_pill_inside() {
        let track = Track {
            width: 300.0,
            pill: Some((20.0, 270.0)),
        };
        let mut pet = Motion::new(3);
        pet.set_mood(Mood::Working, true, 0.0);
        let mut now = 0.0;
        for frame in run(&mut pet, &mut now, 40_000.0, track) {
            assert!(frame.pill_offset_px >= -16.0 && frame.pill_offset_px <= 0.0);
        }
    }

    /// 换腿一次平均走了多少像素；`walking` 挑出要看的那几帧。
    fn stride(frames: &[Frame], x: impl Fn(&Frame) -> Option<f32>) -> f32 {
        let (mut moved, mut flips) = (0.0, 0);
        for pair in frames.windows(2) {
            if let (Some(a), Some(b)) = (x(&pair[0]), x(&pair[1])) {
                moved += (b - a).abs();
                flips += usize::from(pair[0].pose != pair[1].pose);
            }
        }
        moved / flips.max(1) as f32
    }

    #[test]
    fn feet_keep_pace_with_the_ground() {
        let mut pet = Motion::new(7);
        pet.set_mood(Mood::Idle, false, 0.0);
        let mut now = 0.0;
        let frames = run(&mut pet, &mut now, 50_000.0, WIDE);
        let strolling = stride(&frames, |f| f.walking.then_some(f.pos_pct * 7.0));
        let track = Track {
            width: 700.0,
            pill: Some((250.0, 450.0)),
        };
        pet.pos = 88.0;
        pet.set_mood(Mood::Working, true, now);
        let frames = run(&mut pet, &mut now, 60_000.0, track);
        let rushing = stride(&frames, |f| f.walking.then_some(f.center_px.unwrap()));
        let pushing = stride(&frames, |f| (!f.walking).then_some(f.pill_offset_px));
        // 一格像素画在屏幕上是 2 像素；赶路时一步两格。
        assert!(
            (1.8..=2.6).contains(&strolling)
                && (3.5..=5.0).contains(&rushing)
                && (1.8..=2.6).contains(&pushing),
            "{strolling} {rushing} {pushing}"
        );
    }

    #[test]
    fn rests_at_the_ends_and_now_and_then_midway() {
        let track = Track {
            width: 700.0,
            pill: Some((250.0, 450.0)),
        };
        let mut pet = Motion::new(7);
        pet.set_mood(Mood::Working, true, 0.0);
        let mut now = 0.0;
        // 每次停下的位置与停了几帧。
        let mut stops: Vec<(f32, u32)> = Vec::new();
        let mut last = 0.0;
        for frame in run(&mut pet, &mut now, 180_000.0, track) {
            if frame.walking {
                continue;
            }
            if frame.pill_offset_px != last {
                stops.push((frame.pill_offset_px, 0));
            } else if let Some(stop) = stops.last_mut() {
                stop.1 += 1;
            }
            last = frame.pill_offset_px;
        }
        // 最后一次可能还没停完。
        stops.pop();
        stops.retain(|s| s.1 > 5);
        type Stops = Vec<(f32, u32)>;
        let (ends, midway): (Stops, Stops) = stops.iter().partition(|s| s.0.abs() == TUG_TRAVEL);
        assert!(ends.len() > 10 && midway.len() > 2, "{stops:?}");
        // 每次停的时间不一样，但都在范围里（每帧 33 毫秒）。
        assert!(ends.iter().any(|s| s.1 != ends[0].1));
        assert!(stops.iter().all(|s| (17..=47).contains(&s.1)), "{stops:?}");
    }

    #[test]
    fn a_pill_changing_width_never_jumps() {
        let mut pet = Motion::new(3);
        pet.set_mood(Mood::Working, true, 0.0);
        let mut now = 0.0;
        let mut last: Option<f32> = None;
        // 窄窗口里胶囊几乎占满：计时每秒变化，宽度跟着差一两像素。
        for second in 0..180 {
            let wobble = [0.0, 1.5, 0.5, 2.0][second % 4];
            let track = Track {
                width: 380.0,
                pill: Some((40.0 - wobble / 2.0, 300.0 + wobble / 2.0)),
            };
            for frame in run(&mut pet, &mut now, 1_000.0, track) {
                if let Some(last) = last {
                    let jump = (frame.pill_offset_px - last).abs();
                    assert!(jump < 3.0, "{second}s: {jump}");
                }
                last = Some(frame.pill_offset_px);
            }
        }
    }

    #[test]
    fn never_snaps_from_one_lean_to_another() {
        let track = Track {
            width: 700.0,
            pill: Some((250.0, 450.0)),
        };
        let (mut pet, mut now) = idle();
        let mut frames = run(&mut pet, &mut now, 30_000.0, WIDE);
        pet.typed(now);
        frames.extend(run(&mut pet, &mut now, 6_000.0, WIDE));
        pet.set_mood(Mood::Working, true, now);
        frames.extend(run(&mut pet, &mut now, 30_000.0, track));
        pet.set_mood(Mood::Idle, false, now);
        frames.extend(run(&mut pet, &mut now, 2_000.0, WIDE));
        let snap = frames
            .windows(2)
            .map(|p| (p[1].lean_deg - p[0].lean_deg).abs())
            .fold(0.0, f32::max);
        assert!(snap < 6.5, "{snap}");
        assert_eq!(frames.last().unwrap().lean_deg, 0.0);
    }

    #[test]
    fn stays_put_without_movement_and_rarely_redraws() {
        // 站着不动时每次眨眼只需要两帧。
        let (mut idle, mut now) = idle();
        assert!(run(&mut idle, &mut now, 3_400.0, WIDE).len() < 8);
        // 睡熟之后几乎不再重画。
        run(&mut idle, &mut now, 200_000.0, WIDE);
        assert_eq!(idle.tick(now, WIDE).pose, Pose::Rest);
        assert!(run(&mut idle, &mut now, 120_000.0, WIDE).len() < 5);
    }

    #[test]
    fn it_cheers_in_place_after_a_turn_and_waves_when_asked() {
        let (mut pet, mut now) = idle();
        let start = pet.tick(now, WIDE).pos_pct;
        pet.cheer(now);
        let jump = run(&mut pet, &mut now, 700.0, WIDE);
        assert!(jump.iter().any(|f| f.lift_px > 5.0));
        assert!(jump.iter().all(|f| f.pos_pct == start && !f.walking));
        pet.set_mood(Mood::Asking, false, now);
        let asking = run(&mut pet, &mut now, 2_000.0, WIDE);
        assert!(asking.iter().any(|f| f.pose == Pose::Wave));
        assert!(asking.iter().any(|f| f.pose == Pose::Stand));
        assert!(asking.iter().all(|f| f.ask.is_some()));
    }
}
