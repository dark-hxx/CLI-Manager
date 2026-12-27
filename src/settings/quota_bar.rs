//! 信息栏的套餐额度：Claude、Codex 与 Antigravity 各自轮询，互不等待。
use super::status_bar::BarColors;
use crate::{
    connections::ProjectProxy,
    model::Tool,
    quota::{Failure, Outcome, Period, Plan, Quota, Target, Tier, query},
    style::*,
    workspace::Workspace,
};
use gpui::{Div, Window, prelude::*, px, rgba};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_secs(5 * 60);
/// agy 每次查询都要启动自身和它的 MCP 服务，成功后隔久一些。
const AGY_INTERVAL: Duration = Duration::from_secs(15 * 60);
const MANUAL: Duration = Duration::from_secs(10);
const KEPT: usize = 8;

struct Slot {
    target: Target,
    quota: Quota,
    checked: Instant,
}

#[derive(Default)]
struct Source {
    // 按账号保留结果，来回切换项目时不重复请求。
    slots: Vec<Slot>,
    refresh: Option<async_channel::Sender<()>>,
    wanted: Option<Target>,
    forced: bool,
    loading: bool,
}

impl Source {
    fn slot(&self, target: &Target) -> Option<&Slot> {
        self.slots.iter().find(|s| &s.target == target)
    }

    fn due(&self, target: &Target, now: i64) -> bool {
        self.slot(target).is_none_or(|slot| {
            let age = slot.checked.elapsed();
            let interval = match target {
                Target::Official {
                    tool: Tool::Agy, ..
                } if slot.quota.failure.is_none() => AGY_INTERVAL,
                _ => INTERVAL,
            };
            age >= interval || age >= MANUAL && (self.forced || slot.quota.rolled_over(now))
        })
    }

    fn store(&mut self, target: Target, outcome: Outcome, now: i64) {
        let last = self
            .slots
            .iter()
            .position(|s| s.target == target)
            .map(|i| self.slots.remove(i).quota);
        if self.slots.len() >= KEPT {
            self.slots.remove(0);
        }
        self.slots.push(Slot {
            target,
            quota: Quota::update(last, outcome, now),
            checked: Instant::now(),
        });
    }
}

/// 依次为 Claude（24）、Codex（25）与 Antigravity（26）。
#[derive(Default)]
pub(super) struct QuotaBar([Source; 3]);

const TOOLS: [Tool; 3] = [Tool::Claude, Tool::Codex, Tool::Agy];

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

fn percent(tier: &Tier) -> u64 {
    // 未到 100% 时不能进位成已用完。
    if tier.used < 100. {
        (tier.used.round() as u64).min(99)
    } else {
        tier.used.min(999.) as u64
    }
}

impl Workspace {
    fn quota_target(&self, index: usize) -> Option<Target> {
        if self.bar_height() <= 0.
            || !self
                .prefs
                .appearance
                .info_items()
                .any(|id| id == 24 + index)
        {
            return None;
        }
        let tool = TOOLS[index];
        Some(Target::new(
            tool,
            self.prefs.session_sources.home(tool).map(ToOwned::to_owned),
            self.quota_provider(tool),
        ))
    }

    fn quota_provider(&self, tool: Tool) -> Option<&crate::provider::Managed> {
        self.prefs.provider(self.project()?, tool)?.managed.as_ref()
    }

    /// 刚启用、切换项目或更换账号时立即查询，不等下一次轮询。
    pub(super) fn wake_quota(&mut self) {
        for index in 0..TOOLS.len() {
            let target = self.quota_target(index);
            let source = &mut self.preferences.quota.0[index];
            if source.wanted == target {
                continue;
            }
            if target.is_some()
                && let Some(sender) = &source.refresh
            {
                let _ = sender.try_send(());
            }
            source.wanted = target;
        }
    }

    pub(crate) fn start_quota(&mut self, window: &Window, cx: &mut Context<Self>) {
        for index in 0..TOOLS.len() {
            let (sender, refresh) = async_channel::bounded(1);
            self.preferences.quota.0[index].refresh = Some(sender);
            cx.spawn_in(window, async move |view, cx| {
                loop {
                    let Ok(job) = view.update_in(cx, |ui, window, cx| {
                        let target = ui.quota_target(index).filter(|_| window.is_visible())?;
                        let source = &ui.preferences.quota.0[index];
                        if !source.due(&target, now()) {
                            return None;
                        }
                        let provider = ui
                            .quota_provider(TOOLS[index])
                            .filter(|_| matches!(target, Target::Plan { .. }))
                            .cloned();
                        // 只取代理规则，不复制 SSH 主机。
                        let proxy = ui.prefs.connections.for_project(&ProjectProxy::Follow);
                        let source = &mut ui.preferences.quota.0[index];
                        source.forced = false;
                        source.loading = true;
                        cx.notify();
                        Some((target, provider, proxy))
                    }) else {
                        break;
                    };
                    if let Some((target, provider, proxy)) = job {
                        let (target, outcome) = cx
                            .background_executor()
                            .spawn(async move {
                                let outcome = query(&target, provider.as_ref(), &proxy);
                                (target, outcome)
                            })
                            .await;
                        // 结果按账号存放，期间切换了项目也不会显示到别的账号上。
                        if view
                            .update_in(cx, |ui, _, cx| {
                                let source = &mut ui.preferences.quota.0[index];
                                source.loading = false;
                                source.store(target, outcome, now());
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Self::wait_for_sample(
                        cx.background_executor().timer(Duration::from_secs(2)),
                        &refresh,
                    )
                    .await;
                }
            })
            .detach();
        }
    }

    fn refresh_quota(&mut self, index: usize, cx: &mut Context<Self>) {
        let source = &mut self.preferences.quota.0[index];
        if source.loading {
            return;
        }
        source.forced = true;
        if let Some(sender) = &source.refresh {
            let _ = sender.try_send(());
        }
        cx.notify();
    }

    fn quota_period(&self, period: &Period, short: bool) -> String {
        match period {
            Period::FiveHour if short => "5h".into(),
            Period::FiveHour => self.t("5 小时", "5 hours").into(),
            Period::Week if short => self.t("周", "wk").into(),
            Period::Week => self.t("每周", "Weekly").into(),
            Period::ModelWeek(name) => format!("{} {name}", self.t("每周", "Weekly")),
            Period::Hours(n) if *n >= 24 && n % 24 == 0 => {
                format!(
                    "{}{}",
                    n / 24,
                    if short { "d" } else { self.t(" 天", " days") }
                )
            }
            Period::Hours(n) => {
                format!(
                    "{n}{}",
                    if short {
                        "h"
                    } else {
                        self.t(" 小时", " hours")
                    }
                )
            }
        }
    }

    fn quota_failure(&self, failure: &Failure, tool: Tool) -> String {
        let name = tool.label();
        let english = self.lang() == crate::model::Language::English;
        match failure {
            Failure::SignedOut if english => {
                format!("No subscription login found. Sign in to {name} first.")
            }
            Failure::SignedOut => format!("未找到套餐登录信息，请先在 {name} 登录官方账号"),
            Failure::Pending if english => {
                format!("Login token expired. {name} refreshes it on its next run.")
            }
            Failure::Pending => format!("登录令牌已过期，下次运行 {name} 时自动刷新"),
            Failure::Expired => self
                .t("登录已过期，请重新登录", "Login expired. Sign in again.")
                .into(),
            Failure::Denied => self
                .t(
                    "凭据被拒绝，请重新登录或检查密钥",
                    "Credentials rejected. Sign in again or check the key.",
                )
                .into(),
            Failure::NoPlan => self
                .t(
                    "服务商未返回套餐，可能没有订阅",
                    "The provider returned no plan. You may not have a subscription.",
                )
                .into(),
            Failure::Key => self
                .t(
                    "无法读取供应商密钥，请重新填写",
                    "Provider key unavailable. Enter it again.",
                )
                .into(),
            Failure::Proxy => self
                .t("全局代理配置无效", "Invalid global proxy settings")
                .into(),
            Failure::Http(429) => self
                .t(
                    "查询过于频繁，稍后重试",
                    "Too many requests. Will retry later.",
                )
                .into(),
            Failure::Http(code) => {
                format!("{} HTTP {code}", self.t("服务返回", "Service returned"))
            }
            Failure::Format => self.t("返回内容无法识别", "Unrecognized response").into(),
            Failure::Network => self.t("网络请求失败", "Network request failed").into(),
            Failure::Missing if english => format!("{name} not found in PATH"),
            Failure::Missing => format!("未在 PATH 中找到 {name}"),
            Failure::Outdated if english => {
                format!("Update {name} to 1.1.11 or later to check quota")
            }
            Failure::Outdated => format!("{name} 版本过低，请升级到 1.1.11 或更高版本"),
            Failure::Gateway if english => format!("{name} uses a gateway, no account quota"),
            Failure::Gateway => format!("{name} 正在使用网关，没有账号额度"),
            Failure::Cli if english => {
                format!("{name} returned no quota. Run it to check sign-in and network.")
            }
            Failure::Cli => format!("{name} 未返回额度，请运行它确认登录和网络正常"),
        }
    }

    fn quota_reset(&self, at: i64, now: i64) -> String {
        let left = at - now;
        if left <= 0 {
            return self.t("已重置，等待更新", "reset, updating").into();
        }
        let minutes = (left + 59) / 60;
        let (days, hours, rest) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
        let units = [
            (days, self.t("天", "d")),
            (hours, self.t("小时", "h")),
            (rest, self.t("分", "m")),
        ];
        let first = units.iter().position(|u| u.0 > 0).unwrap_or(2);
        let span = units[first..]
            .iter()
            .take(2)
            .filter(|u| u.0 > 0)
            .map(|(n, unit)| format!("{n}{unit}"))
            .collect::<Vec<_>>()
            .join(if self.lang() == crate::model::Language::English {
                " "
            } else {
                ""
            });
        let clock = jiff::Timestamp::from_second(at).map_or_else(
            |_| String::new(),
            |t| {
                t.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%m-%d %H:%M")
                    .to_string()
            },
        );
        if self.lang() == crate::model::Language::English {
            format!("resets in {span} ({clock})")
        } else {
            format!("{span}后重置（{clock}）")
        }
    }

    /// 显示值、提示和用于预警的最高百分比。
    fn quota_text(&self, index: usize) -> (String, String, u64) {
        let tool = TOOLS[index];
        let source = &self.preferences.quota.0[index];
        let mut lines = vec![self.labels()[24 + index].to_owned()];
        let Some(target) = &source.wanted else {
            return ("—".into(), lines.remove(0), 0);
        };
        lines[0].push_str(&match target {
            Target::Official { .. } => self.t(" · 官方账号", " · Official account").to_owned(),
            Target::Plan { plan, .. } => format!(" · {}", Plan::label(*plan)),
        });
        let Some(slot) = source.slot(target) else {
            lines.push(self.t("正在查询额度…", "Checking quota…").into());
            return ("—".into(), lines.join("\n"), 0);
        };
        let now = now();
        let (mut value, mut peak) = ("—".to_owned(), 0);
        if let Some((report, at)) = &slot.quota.report {
            if let Some(plan) = &report.plan {
                lines[0].push_str(&format!(" · {plan}"));
            }
            let main = report.main();
            // 重置后旧百分比已失效，等新结果，不当作当前用量。
            let shown = |t: &Tier| t.resets.is_none_or(|reset| reset > now);
            value = main
                .iter()
                .map(|t| {
                    let period = self.quota_period(&t.period, true);
                    if shown(t) {
                        format!("{period} {}%", percent(t))
                    } else {
                        format!("{period} —")
                    }
                })
                .collect::<Vec<_>>()
                .join(" · ");
            peak = main
                .iter()
                .filter(|t| shown(t))
                .map(|t| percent(t))
                .max()
                .unwrap_or_default();
            for t in &report.tiers {
                let mut line = t.group.map(|g| format!("{g} · ")).unwrap_or_default();
                line.push_str(&format!(
                    "{} · {} {}%",
                    self.quota_period(&t.period, false),
                    self.t("已用", "used"),
                    percent(t)
                ));
                if let Some(reset) = t.resets {
                    line.push_str(&format!(" · {}", self.quota_reset(reset, now)));
                }
                lines.push(line);
            }
            if let Some(used) = report.extra {
                lines.push(format!(
                    "{} · {} {used:.0}%",
                    self.t("额外用量", "Extra usage"),
                    self.t("已用", "used")
                ));
            }
            if let Some(credits) = report.credits {
                lines.push(format!("{} · {credits:.2}", self.t("点数余额", "Credits")));
            }
            let minutes = (now - at).max(0) / 60;
            lines.push(match (minutes, self.lang()) {
                (0, _) => self.t("刚刚更新", "Updated just now").into(),
                (n, crate::model::Language::English) => format!("Updated {n} min ago"),
                (n, _) => format!("{n} 分钟前更新"),
            });
        }
        if let Some(failure) = &slot.quota.failure {
            let mut line = self.quota_failure(failure, tool);
            if slot.quota.report.is_some() {
                line.push_str(self.t("（显示上次结果）", " (showing previous result)"));
            }
            lines.push(line);
        }
        lines.push(
            if source.loading {
                self.t("正在刷新…", "Refreshing…")
            } else {
                self.t("点击刷新", "Click to refresh")
            }
            .into(),
        );
        (value, lines.join("\n"), peak)
    }

    pub(super) fn quota_item(
        &self,
        id: usize,
        colors: BarColors,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let index = id - 24;
        let (value, tip, peak) = self.quota_text(index);
        let tone = colors.pressure(peak).unwrap_or(colors.value);
        row().h_full().flex_none().child(
            row()
                .id(("terminal-quota", id))
                .flex_none()
                .gap(px(6.))
                .h(px(20.))
                .mx(px(-4.))
                .px(px(4.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |s| s.bg(rgba(colors.foreground << 8 | 0x14)))
                .tooltip(p.tip(tip))
                .on_click(cx.listener(move |ui, _, _, cx| ui.refresh_quota(index, cx)))
                .child(crate::artwork::brand(
                    self.info_meta(id).0,
                    15.,
                    colors.value,
                ))
                .child(text(value, 11.5, tone).whitespace_nowrap()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed() -> Outcome {
        Outcome::failed(Failure::Network)
    }

    #[test]
    fn accounts_are_cached_separately_and_manual_refresh_is_throttled() {
        let target = |home: &str| Target::Official {
            tool: Tool::Codex,
            home: Some(home.into()),
        };
        let mut source = Source::default();
        assert!(source.due(&target("a"), 0));
        source.store(target("a"), failed(), 0);
        assert!(source.due(&target("b"), 0) && !source.due(&target("a"), 0));
        source.forced = true;
        assert!(!source.due(&target("a"), 0));
        source.slots[0].checked -= MANUAL;
        assert!(source.due(&target("a"), 0));
        source.forced = false;
        assert!(!source.due(&target("a"), 0));
        for i in 0..20 {
            source.store(target(&i.to_string()), failed(), 0);
        }
        assert_eq!(source.slots.len(), KEPT);
        assert!(source.slot(&target("a")).is_none());
    }

    #[test]
    fn agy_waits_longer_after_success_but_retries_failures_normally() {
        let target = Target::Official {
            tool: Tool::Agy,
            home: None,
        };
        let mut source = Source::default();
        source.store(target.clone(), failed(), 0);
        source.slots[0].checked -= INTERVAL;
        assert!(source.due(&target, 0));
        source.slots[0].quota.failure = None;
        assert!(!source.due(&target, 0));
        source.slots[0].checked -= AGY_INTERVAL - INTERVAL;
        assert!(source.due(&target, 0));
    }

    #[test]
    fn rounding_never_reports_an_unfinished_window_as_used_up() {
        let used = |used| {
            percent(&Tier {
                group: None,
                period: Period::Week,
                used,
                resets: None,
            })
        };
        assert_eq!(
            [used(0.2), used(28.5), used(99.7), used(100.)],
            [0, 29, 99, 100]
        );
    }
}
