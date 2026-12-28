//! 呼吸灯沿用侧栏主题绿；悬停提示反映本机配置，不代表 CLI 已授权。
use super::*;
use crate::settings::HookStatus as Status;
use gpui::{Animation, AnimationExt, rgba};
use std::time::Duration;

fn status(results: impl Iterator<Item = Status>) -> Status {
    let mut installed = false;
    let mut incomplete = false;
    let mut pending = false;
    for s in results {
        match s {
            Status::Checking => return Status::Checking,
            Status::Missing => continue,
            Status::Pending => pending = true,
            Status::Partial => {
                installed = true;
                incomplete = true;
            }
            Status::Installed => installed = true,
            _ => incomplete = true,
        }
    }
    if pending {
        Status::Pending
    } else if installed && incomplete {
        Status::Partial
    } else if installed {
        Status::Installed
    } else {
        Status::Missing
    }
}

impl Workspace {
    pub(super) fn sidebar_hook_tip(&self) -> &'static str {
        let n = &self.prefs.appearance.notifications;
        // 与原版一样，Antigravity 单独管理，不参与其它 CLI 的安装状态汇总。
        let managed = n.bridges.iter().chain(&n.extra[..3]).chain(&n.extra[4..]);
        if !managed.clone().any(|v| *v) {
            return if n.extra[3] {
                self.t("管理 Antigravity Hook", "Manage Antigravity hooks")
            } else {
                self.t("Hook 桥接已关闭", "Hook bridges disabled")
            };
        }
        let primary = (0..2)
            .filter(|&i| n.bridges[i])
            .map(|i| self.primary_hook_status(i));
        let extra = [0, 1, 2, 4]
            .into_iter()
            .filter(|&i| n.extra[i])
            .map(|i| self.preferences.native.extra_status(i));
        match status(primary.chain(extra)) {
            Status::Checking => self.t("正在检查 Hook 配置", "Checking hooks…"),
            Status::Pending => self.t(
                "Codex Hook 待审核 · 打开设置",
                "Codex hooks need review · Open settings",
            ),
            Status::Missing
            | Status::Absent
            | Status::Conflict
            | Status::Error
            | Status::Unsupported => self.t(
                "Hook 未配置或需检查 · 打开设置",
                "Hooks missing or unavailable · Open settings",
            ),
            Status::Partial => self.t(
                "Hook 部分已配置 · 打开设置",
                "Hooks partially configured · Open settings",
            ),
            Status::Installed => {
                self.t("Hook 已配置 · 打开设置", "Hooks configured · Open settings")
            }
        }
    }
}

// 原版 tab-runtime-breathe 每半周期分别使用 cubic-bezier(.2, 0, 0, 1)。
pub(crate) fn expansion(phase: f32) -> f32 {
    let elapsed = (phase * 2.) % 1.;
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..12 {
        let t = (lo + hi) * 0.5;
        let x = 0.6 * t * (1. - t) * (1. - t) + t * t * t;
        if x < elapsed {
            lo = t;
        } else {
            hi = t;
        }
    }
    let eased = lo * lo * (3. - 2. * lo);
    if phase >= 1. {
        0.
    } else if phase < 0.5 {
        eased
    } else {
        1. - eased
    }
}

pub(super) fn indicator(color: u32, low_memory: bool) -> impl IntoElement {
    row()
        .relative()
        .size(px(17.))
        .justify_center()
        .child(dot(color).size(px(9.)))
        .with_animation(
            "hook-breathe",
            Animation::new(Duration::from_millis(1800))
                .repeat()
                .with_max_fps(if low_memory { 8. } else { 20. })
                .with_easing(expansion),
            move |light, t| {
                let halo = rgba(color << 8 | ((0.35 - 0.27 * t) * 255.).round() as u32);
                let spread = 4. * t;
                light.opacity(1. - 0.45 * t).child(
                    div()
                        .absolute()
                        .left(px(4. - spread))
                        .top(px(4. - spread))
                        .size(px(9. + 2. * spread))
                        .rounded_full()
                        .border(px(spread))
                        .border_color(halo),
                )
            },
        )
}

#[test]
fn brightness_and_halo_reverse_at_the_half_cycle() {
    assert_eq!(expansion(0.), 0.);
    assert_eq!(expansion(0.5), 1.);
    assert_eq!(expansion(1.), 0.);
    assert!(expansion(0.25) > 0.8);
    for i in 0..50 {
        let t = i as f32 / 100.;
        assert!(expansion(t) <= expansion(t + 0.01));
        assert!((expansion(t) + expansion(t + 0.5) - 1.).abs() < 0.002);
    }
}

#[test]
fn light_uses_configured_groups_not_notification_preferences() {
    use Status::*;
    assert_eq!(status([].into_iter()), Missing);
    assert_eq!(status([Absent, Missing].into_iter()), Missing);
    assert_eq!(status([Installed, Absent].into_iter()), Partial);
    assert_eq!(status([Partial].into_iter()), Partial);
    assert_eq!(status([Installed, Missing].into_iter()), Installed);
    assert_eq!(status([Pending, Installed].into_iter()), Pending);
    assert_eq!(status([Checking, Installed].into_iter()), Checking);
}
