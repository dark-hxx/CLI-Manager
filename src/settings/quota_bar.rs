//! 信息栏的套餐额度：跟随当前终端的 CLI，各账号分别查询，互不等待。
use super::status_bar::BarColors;
use crate::{
    connections::ProjectProxy,
    model::Tool,
    provider::Managed,
    quota::{Failure, Outcome, Period, Plan, Quota, Target, Tier, query},
    style::*,
    workspace::{Process, Workspace},
};
use gpui::{Div, Window, prelude::*, px, rgba};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_secs(5 * 60);
/// agy 每次查询都要启动自身和它的 MCP 服务，成功后隔久一些。
const AGY_INTERVAL: Duration = Duration::from_secs(15 * 60);
const MANUAL: Duration = Duration::from_secs(10);
const KEPT: usize = 16;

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

impl Workspace {
    /// 当前终端应查询的账号，以及它使用的托管供应商。
    fn quota_target(&self) -> Option<(Target, Option<&Managed>)> {
        if self.bar_height() <= 0. || !self.prefs.appearance.info_items().any(|id| id == 24) {
            return None;
        }
        let tab = self.tab(self.current()?.focus?)?;
        let tool = tab.tool;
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
            Failure::Unsupported => self
                .t(
                    "当前 API 地址没有可查询的额度",
                    "This API address has no quota to query",
                )
                .into(),
            Failure::NeedKey(plan) => {
                let content = match plan {
                    Plan::Volcengine => "AccessKeyId:SecretAccessKey",
                    Plan::ZhipuCn | Plan::ZhipuGlobal => self.t("组织ID:项目ID", "orgID:projectID"),
                    _ => "Management API Key",
                };
                let name = plan.label();
                if english {
                    format!("Add a spare key named \"quota\" to the {name} provider: {content}")
                } else {
                    format!("请在 {name} 供应商详情中添加名为“额度”的备用密钥，内容为 {content}")
                }
            }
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
            Failure::Http(410) => self
                .t(
                    "服务商已停用额度查询接口",
                    "The provider retired its quota API",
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
    fn quota_text(&self, target: &Target) -> (String, String, u64) {
        let source = &self.preferences.quota;
        let tool = target.tool();
        let slot = source.slot(target);
        let mut lines = vec![format!("{} {}", tool.label(), self.t("额度", "quota"))];
        let named = slot
            .and_then(|slot| slot.quota.report.as_ref())
            .and_then(|(report, _)| report.source);
        let unsupported = slot.is_some_and(|slot| slot.quota.failure == Some(Failure::Unsupported));
        let account = match target {
            Target::Plan { plan, .. } => Some(plan.label()),
            Target::Official { .. } if !unsupported => {
                Some(named.unwrap_or(self.t("官方账号", "Official account")))
            }
            _ => None,
        };
        if let Some(account) = account {
            lines[0].push_str(&format!(" · {account}"));
        }
        let Some(slot) = slot else {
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
            if !report.balances.is_empty() {
                value = report
                    .balances
                    .iter()
                    .map(money)
                    .collect::<Vec<_>>()
                    .join(" · ");
                // 余额没有总量可比，用完才提醒。
                if report.balances.iter().all(|(_, n)| *n <= 0.) {
                    peak = 100;
                }
                let mut line = format!("{} {value}", self.t("余额", "Balance"));
                if !report.bonus.is_empty() {
                    let bonus = report.bonus.iter().map(money).collect::<Vec<_>>();
                    line.push_str(&format!(
                        " · {} {}",
                        self.t("赠金", "bonus"),
                        bonus.join(" · ")
                    ));
                }
                lines.push(line);
            }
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
            if source.loading.contains(target) {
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
        colors: BarColors,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        // 普通 Shell 和没有额度来源的 CLI 不占位置。
        let target = self.preferences.quota.wanted.as_ref()?;
        let (value, tip, peak) = self.quota_text(target);
        let tone = colors.pressure(peak).unwrap_or(colors.value);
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
                .tooltip(p.tip(tip))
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
