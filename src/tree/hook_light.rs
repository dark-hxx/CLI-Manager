//! 侧栏灯只反映本机 Hook 配置，不代表 CLI 已授权或正在运行。
use super::*;
use gpui::{Animation, AnimationExt, rgba};
use std::time::Duration;

#[derive(Debug, PartialEq)]
enum Status {
    Missing,
    Partial,
    Installed,
}

fn status(results: impl Iterator<Item = bool>) -> Status {
    let mut found = false;
    let mut missing = false;
    for installed in results {
        found |= installed;
        missing |= !installed;
    }
    match (found, missing) {
        (false, _) => Status::Missing,
        (true, true) => Status::Partial,
        (true, false) => Status::Installed,
    }
}

impl Workspace {
    pub(super) fn sidebar_hook_light(&self, p: Theme) -> (u32, &'static str) {
        let n = &self.prefs.appearance.notifications;
        // 与原版一样，Antigravity 单独管理，不参与五种 CLI 的安装状态汇总。
        if !n.bridges.iter().chain(&n.extra[..3]).any(|v| *v) {
            let tip = if n.extra[3] {
                self.t("管理 Antigravity Hook", "Manage Antigravity hooks")
            } else {
                self.t("Hook 桥接已关闭", "Hook bridges disabled")
            };
            return (p.muted, tip);
        }
        let primary = n
            .bridges
            .iter()
            .zip(&self.agents.bridge_checks)
            .filter(|(enabled, _)| **enabled)
            .flat_map(|(_, checks)| checks.iter().flatten())
            .map(|check| *check == Ok(true));
        let extra = (0..3).filter(|&i| n.extra[i]).filter_map(|i| {
            self.preferences
                .native
                .hook_installed(i)
                .or_else(|| self.prefs.appearance.bridge_dirs[i].as_ref().map(|_| false))
        });
        match status(primary.chain(extra)) {
            Status::Missing => (
                p.muted,
                self.t(
                    "Hook 未配置或需检查 · 打开设置",
                    "Hooks missing or unavailable · Open settings",
                ),
            ),
            Status::Partial => (
                if p.light_surface() {
                    0xb86c0c
                } else {
                    0xf2b84c
                },
                self.t(
                    "Hook 部分已配置 · 打开设置",
                    "Hooks partially configured · Open settings",
                ),
            ),
            Status::Installed => (
                p.green,
                self.t("Hook 已配置 · 打开设置", "Hooks configured · Open settings"),
            ),
        }
    }
}

// 原版 tab-runtime-breathe 每半周期分别使用 cubic-bezier(.2, 0, 0, 1)。
fn expansion(phase: f32) -> f32 {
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
    assert_eq!(status([].into_iter()), Status::Missing);
    assert_eq!(status([false, false].into_iter()), Status::Missing);
    assert_eq!(status([true, false].into_iter()), Status::Partial);
    assert_eq!(status([true, true].into_iter()), Status::Installed);
}
