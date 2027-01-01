//! 信息栏的套餐额度：跟随当前终端的 CLI，各账号分别查询，互不等待。
use super::{palettes::mix, status_bar::BarColors};
use crate::{
    connections::ProjectProxy,
    model::Tool,
    provider::Managed,
    quota::{Failure, Outcome, Period, Quota, Report, Target, Tier, query},
    style::*,
    workspace::{Process, Workspace},
};
use gpui::{BoxShadow, Div, FontWeight, WeakEntity, Window, point, prelude::*, px, rgb, rgba};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_secs(5 * 60);
/// agy 每次查询都要启动自身和它的 MCP 服务，成功后隔久一些。
const AGY_INTERVAL: Duration = Duration::from_secs(15 * 60);
const MANUAL: Duration = Duration::from_secs(10);
const KEPT: usize = 16;
const WIDTH: f32 = 320.;

struct Slot {
    target: Target,
    quota: Quota,
    checked: Instant,
}

#[derive(Default)]
pub(super) struct QuotaBar {
    // 按账号保留结果，来回切换终端时不重复请求。
    slots: Vec<Slot>,
    refresh: Option<async_channel::Sender<()>>,
    wanted: Option<Target>,
    forced: Option<Target>,
    loading: Vec<Target>,
}

impl QuotaBar {
    fn slot(&self, target: &Target) -> Option<&Slot> {
        self.slots.iter().find(|s| &s.target == target)
    }

    /// 有可显示的结果才返回；查询不到、还没查完或窗口都已重置时整项隐藏。
    fn shown(&self, target: &Target, now: i64) -> Option<(&Quota, &Report, i64)> {
        let quota = &self.slot(target)?.quota;
        let (report, at) = quota.report.as_ref()?;
        (!report.balances.is_empty() || report.main().iter().any(|t| current(t, now)))
            .then_some((quota, report, *at))
    }

    fn refreshing(&self, target: &Target) -> bool {
        self.loading.contains(target) || self.forced.as_ref() == Some(target)
    }

    fn due(&self, target: &Target, now: i64) -> bool {
        if self.loading.contains(target) {
            return false;
        }
        self.slot(target).is_none_or(|slot| {
            let age = slot.checked.elapsed();
            let interval = match target {
                Target::Official {
                    tool: Tool::Agy, ..
                } if slot.quota.failure.is_none() => AGY_INTERVAL,
                _ => INTERVAL,
            };
            age >= interval
                || age >= MANUAL
                    && (self.forced.as_ref() == Some(target) || slot.quota.rolled_over(now))
        })
    }

    fn store(&mut self, target: Target, outcome: Outcome, now: i64) {
        self.loading.retain(|t| t != &target);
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

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// 重置后旧百分比已失效，等新结果，不当作当前用量。
fn current(tier: &Tier, now: i64) -> bool {
    tier.resets.is_none_or(|reset| reset > now)
}

fn percent(tier: &Tier) -> u64 {
    // 未到 100% 时不能进位成已用完。
    if tier.used < 100. {
        (tier.used.round() as u64).min(99)
    } else {
        tier.used.min(999.) as u64
    }
}

fn money(balance: &(String, f64)) -> String {
    let (currency, amount) = balance;
    match currency.as_str() {
        "CNY" => format!("¥{amount:.2}"),
        "USD" => format!("${amount:.2}"),
        _ => format!("{amount:.2} {currency}"),
    }
}

/// 悬停卡片。每次绘制都取最新结果，点击刷新后不必移开指针。
struct QuotaCard(WeakEntity<Workspace>);

impl Render for QuotaCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = self.0.upgrade().and_then(|ui| ui.read(cx).quota_card());
        // 提示贴着指针，留出底边以免盖住栏内数值。
        gpui::div().pb(px(16.)).children(card)
    }
}

impl Workspace {
    /// 当前终端应查询的账号，以及它使用的托管供应商。
    fn quota_target(&self) -> Option<(Target, Option<&Managed>)> {
        if self.bar_height() <= 0. || !self.prefs.appearance.info_items().any(|id| id == 24) {
            return None;
        }
        let tab = self.tab(self.current()?.focus?)?;
        let tool = tab.tool;
        // 远程标签用的是对方电脑上的账号，不能拿本机额度顶替。
        if tab.remote.is_some() {
            return None;
        }
        if !Target::supported(tool) {
            return None;
        }
        let project = self.prefs.project(tab.project)?;
        // 已打开的终端沿用启动时的供应商，之后改了项目绑定也不影响它。
        let provider = if matches!(tab.process, Process::Open(_)) {
            match &tab.provider {
                Some(name) => Some(
                    self.prefs
                        .providers
                        .iter()
                        .find(|p| p.tool == tool && &p.name == name)?,
                ),
                None => None,
            }
        } else {
            self.prefs.provider(project, tool)
        };
        if let Some(provider) = provider {
            let managed = provider.managed.as_ref();
            return Some((Target::provider(tool, managed), managed));
        }
        // 远端和发行版里的登录信息不在本机，不能拿本机账号顶替。
        let home = self.prefs.session_sources.home(tool);
        let remote = project.ssh.is_some()
            || crate::wsl::hosts_cli(project, self.prefs.shell)
                && home.is_none_or(|home| crate::wsl::unc(home).is_none());
        (!remote).then(|| {
            let home = home.map(ToOwned::to_owned);
            (Target::Official { tool, home }, None)
        })
    }

    /// 刚启用、切换终端或更换账号时立即查询，不等下一次轮询。
    pub(super) fn wake_quota(&mut self) {
        let target = self.quota_target().map(|(target, _)| target);
        let source = &mut self.preferences.quota;
        if source.wanted == target {
            return;
        }
        if target.is_some()
            && let Some(sender) = &source.refresh
        {
            let _ = sender.try_send(());
        }
        source.wanted = target;
    }

    pub(crate) fn start_quota(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (sender, refresh) = async_channel::bounded(1);
        self.preferences.quota.refresh = Some(sender);
        cx.spawn_in(window, async move |view, cx| {
            while view
                .update_in(cx, |ui, window, cx| {
                    if window.is_visible() {
                        ui.poll_quota(cx);
                    }
                })
                .is_ok()
            {
                Self::wait_for_sample(
                    cx.background_executor().timer(Duration::from_secs(2)),
                    &refresh,
                )
                .await;
            }
        })
        .detach();
    }

    fn poll_quota(&mut self, cx: &mut Context<Self>) {
        let Some((target, provider)) = self.quota_target() else {
            return;
        };
        if !self.preferences.quota.due(&target, now()) {
            return;
        }
        let provider = provider.cloned();
        // 只取代理规则，不复制 SSH 主机。
        let proxy = self.prefs.connections.for_project(&ProjectProxy::Follow);
        let source = &mut self.preferences.quota;
        source.forced = None;
        source.loading.push(target.clone());
        cx.notify();
        // 单独执行，agy 等慢查询不耽误切换后的另一个账号。
        cx.spawn(async move |view, cx| {
            let (target, outcome) = cx
                .background_executor()
                .spawn(async move {
                    let outcome = query(&target, provider.as_ref(), &proxy);
                    (target, outcome)
                })
                .await;
            // 结果按账号存放，期间切换了终端也不会显示到别的账号上。
            let _ = view.update(cx, |ui, cx| {
                ui.preferences.quota.store(target, outcome, now());
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_quota(&mut self, cx: &mut Context<Self>) {
        let source = &mut self.preferences.quota;
        source.forced = source.wanted.clone();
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
            Period::Month if short => self.t("月", "mo").into(),
            Period::Month => self.t("每月", "Monthly").into(),
            Period::Credits if short => self.t("额度", "quota").into(),
            Period::Credits => self.t("总额度", "Total quota").into(),
            Period::Model(name) => (*name).into(),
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

    /// 沿用上次结果时说明原因；其余失败没有可显示的内容，整项隐藏。
    fn quota_failure(&self, failure: &Failure, tool: Tool) -> Option<String> {
        let name = tool.label();
        let english = self.lang() == crate::model::Language::English;
        Some(match failure {
            Failure::Pending if english => {
                format!("Login token expired. {name} refreshes it on its next run.")
            }
            Failure::Pending => format!("登录令牌已过期，下次运行 {name} 时自动刷新"),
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
            Failure::Cli if english => format!("{name} returned no quota"),
            Failure::Cli => format!("{name} 未返回额度"),
            _ => return None,
        })
    }

    fn quota_reset(&self, at: i64, now: i64) -> String {
        let left = at - now;
        if left <= 0 {
            return self.t("已重置", "reset").into();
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
        if self.lang() == crate::model::Language::English {
            format!("in {span}")
        } else {
            format!("{span}后重置")
        }
    }

    /// 栏内显示值，以及用于预警的最高百分比。
    fn quota_text(&self, report: &Report, now: i64) -> (String, u64) {
        if !report.balances.is_empty() {
            let value = report.balances.iter().map(money).collect::<Vec<_>>();
            // 余额没有总量可比，用完才提醒。
            let empty = report.balances.iter().all(|(_, n)| *n <= 0.);
            return (value.join(" · "), if empty { 100 } else { 0 });
        }
        let main = report.main().into_iter().filter(|t| current(t, now));
        let value = main
            .clone()
            .map(|t| format!("{} {}%", self.quota_period(&t.period, true), percent(t)))
            .collect::<Vec<_>>();
        (value.join(" · "), main.map(percent).max().unwrap_or(0))
    }

    fn quota_card(&self) -> Option<Div> {
        let source = &self.preferences.quota;
        let target = source.wanted.as_ref()?;
        let now = now();
        let (quota, report, at) = source.shown(target, now)?;
        let tool = target.tool();
        let (base, fg) = self.frame_colors();
        let colors = BarColors::new(base, fg);
        let bg = mix(base, fg, 4);
        let label = mix(bg, fg, 62);

        let mut account = match target {
            Target::Plan { plan, .. } => plan.label(),
            _ => report
                .source
                .unwrap_or(self.t("官方账号", "Official account")),
        }
        .to_owned();
        if let Some(plan) = &report.plan {
            account.push_str(&format!(" · {plan}"));
        }
        // 名称、进度条、百分比和重置时间各占一列，多行之间对齐。
        let meter = |name: String, used: Option<u64>, reset: String| {
            let ink = colors.pressure(used.unwrap_or(0));
            row()
                .gap(px(8.))
                .child(text(name, 11., label).w(px(62.)).flex_none().truncate())
                .child(
                    row()
                        .flex_1()
                        .h(px(5.))
                        .rounded_full()
                        .bg(rgba(fg << 8 | 0x24))
                        .child(
                            row()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(ink.unwrap_or(colors.success)))
                                .w(gpui::relative(used.unwrap_or(0).min(100) as f32 / 100.)),
                        ),
                )
                .child(
                    text(
                        used.map_or_else(|| "—".into(), |n| format!("{n}%")),
                        11.,
                        ink.unwrap_or(fg),
                    )
                    .w(px(34.))
                    .flex_none()
                    .text_right()
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(reset, 11., label)
                        .w(px(92.))
                        .flex_none()
                        .text_right()
                        .whitespace_nowrap(),
                )
        };
        let amount = |name: &str, value: String| {
            row()
                .justify_between()
                .gap(px(12.))
                .child(text(name.to_owned(), 11., label).flex_none())
                .child(text(value, 11., fg).font_weight(FontWeight::SEMIBOLD))
        };
        let mut rows = Vec::new();
        for (name, list) in [
            (self.t("余额", "Balance"), &report.balances),
            (self.t("赠金", "Bonus"), &report.bonus),
        ] {
            if !list.is_empty() {
                let list = list.iter().map(money).collect::<Vec<_>>();
                rows.push(amount(name, list.join(" · ")));
            }
        }
        let mut group = None;
        for t in &report.tiers {
            if t.group != group {
                group = t.group;
                if let Some(name) = group {
                    rows.push(
                        text(name, 11., fg)
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(!rows.is_empty(), |el| el.mt(px(4.))),
                    );
                }
            }
            rows.push(meter(
                self.quota_period(&t.period, false),
                current(t, now).then(|| percent(t)),
                t.resets
                    .map(|at| self.quota_reset(at, now))
                    .unwrap_or_default(),
            ));
        }
        if let Some(used) = report.extra {
            let name = self.t("额外用量", "Extra usage").into();
            rows.push(meter(name, Some(used.max(0.) as u64), String::new()));
        }
        if let Some(credits) = report.credits {
            rows.push(amount(
                self.t("点数余额", "Credits"),
                format!("{credits:.2}"),
            ));
        }
        let updated = match ((now - at).max(0) / 60, self.lang()) {
            (0, _) => self.t("刚刚更新", "Updated just now").into(),
            (n, crate::model::Language::English) => format!("Updated {n} min ago"),
            (n, _) => format!("{n} 分钟前更新"),
        };
        let action = if source.refreshing(target) {
            self.t("正在刷新…", "Refreshing…")
        } else {
            self.t("点击刷新", "Click to refresh")
        };
        let failure = quota
            .failure
            .as_ref()
            .and_then(|failure| self.quota_failure(failure, tool))
            .map(|why| why + self.t("（显示上次结果）", " (showing previous result)"));
        let line_height = gpui::relative(1.4);
        Some(
            col()
                .w(px(WIDTH))
                .px(px(12.))
                .py(px(10.))
                .line_height(line_height)
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(mix(base, fg, 18)))
                .bg(rgb(bg))
                .shadow(vec![BoxShadow {
                    color: rgba(base << 8 | 0x94).into(),
                    offset: point(px(0.), px(12.)),
                    blur_radius: px(30.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .child(
                    row()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            text(
                                format!("{} {}", tool.label(), self.t("额度", "quota")),
                                12.,
                                fg,
                            )
                            .flex_none()
                            .font_weight(FontWeight(650.)),
                        )
                        .child(text(account, 11., label).min_w_0().truncate()),
                )
                .child(col().mt(px(8.)).gap(px(4.)).children(rows))
                .child(
                    col()
                        .mt(px(8.))
                        .pt(px(8.))
                        .gap(px(3.))
                        .border_t_1()
                        .border_color(rgb(mix(bg, fg, 10)))
                        .children(
                            failure
                                .map(|why| text(why, 11., colors.warning).line_height(line_height)),
                        )
                        .child(
                            row()
                                .justify_between()
                                .child(text(updated, 11., mix(bg, fg, 55)))
                                .child(text(action, 11., mix(bg, fg, 55))),
                        ),
                ),
        )
    }

    pub(super) fn quota_item(
        &self,
        colors: BarColors,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        // 没有额度来源或查询不到时不占位置。
        let source = &self.preferences.quota;
        let target = source.wanted.as_ref()?;
        let now = now();
        let (_, report, _) = source.shown(target, now)?;
        let (value, peak) = self.quota_text(report, now);
        let tone = if source.refreshing(target) {
            colors.icon
        } else {
            colors.pressure(peak).unwrap_or(colors.value)
        };
        let view = cx.entity().downgrade();
        let item = row().h_full().flex_none().child(
            row()
                .id("terminal-quota")
                .flex_none()
                .gap(px(6.))
                .h(px(20.))
                .mx(px(-4.))
                .px(px(4.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |s| s.bg(rgba(colors.foreground << 8 | 0x14)))
                .hoverable_tooltip(move |_, cx| cx.new(|_| QuotaCard(view.clone())).into())
                .on_click(cx.listener(move |ui, _, _, cx| ui.refresh_quota(cx)))
                .child(crate::editor::sized_tool_icon(
                    target.tool(),
                    15.,
                    Theme {
                        text: colors.value,
                        ..p
                    },
                ))
                .child(text(value, 11.5, tone).whitespace_nowrap()),
        );
        Some(item)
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
        let mut source = QuotaBar::default();
        assert!(source.due(&target("a"), 0));
        source.store(target("a"), failed(), 0);
        assert!(source.due(&target("b"), 0) && !source.due(&target("a"), 0));
        source.forced = Some(target("a"));
        assert!(!source.due(&target("a"), 0));
        source.slots[0].checked -= MANUAL;
        assert!(source.due(&target("a"), 0));
        // 查询中的账号不重复请求，也不妨碍其他账号。
        source.loading.push(target("a"));
        assert!(!source.due(&target("a"), 0) && source.due(&target("b"), 0));
        source.loading.clear();
        source.forced = Some(target("b"));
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
        let mut source = QuotaBar::default();
        source.store(target.clone(), failed(), 0);
        source.slots[0].checked -= INTERVAL;
        assert!(source.due(&target, 0));
        source.slots[0].quota.failure = None;
        assert!(!source.due(&target, 0));
        source.slots[0].checked -= AGY_INTERVAL - INTERVAL;
        assert!(source.due(&target, 0));
    }

    #[test]
    fn only_results_with_current_values_are_shown() {
        let target = Target::Official {
            tool: Tool::Codex,
            home: None,
        };
        let mut source = QuotaBar::default();
        assert!(source.shown(&target, 0).is_none());
        for failure in [Failure::Unsupported, Failure::SignedOut, Failure::Network] {
            source.store(target.clone(), Outcome::failed(failure), 0);
            assert!(source.shown(&target, 0).is_none());
        }
        let tier = |period, resets| Tier {
            group: None,
            period,
            used: 20.,
            resets,
        };
        let mut report = Report {
            tiers: vec![
                tier(Period::FiveHour, Some(50)),
                tier(Period::Week, Some(90)),
            ],
            ..Default::default()
        };
        source.slots[0].quota.report = Some((report.clone(), 0));
        // 临时失败沿用上次结果；全部窗口重置后旧数值作废。
        source.store(target.clone(), failed(), 60);
        assert!(source.shown(&target, 60).is_some());
        assert!(source.shown(&target, 90).is_none());
        report.tiers.clear();
        report.balances = vec![("CNY".into(), 0.)];
        source.slots[0].quota.report = Some((report, 0));
        assert!(source.shown(&target, 90).is_some());
    }

    #[test]
    fn balances_use_familiar_currency_signs() {
        let show = |currency: &str, n| money(&(currency.into(), n));
        assert_eq!(show("CNY", 12.345), "¥12.35");
        assert_eq!(show("USD", 0.), "$0.00");
        assert_eq!(show("EUR", 3.2), "3.20 EUR");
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
