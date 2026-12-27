//! 套餐额度：官方订阅、编程套餐的时间窗口，以及按量付费账户的余额。
//! 接口、字段含义与窗口归类移植自 cc-switch（MIT，Copyright (c) 2025 Jason Young）。
//! 只读取 CLI 已有的登录信息，不刷新令牌、不写回，也不记录令牌和响应正文。
//! Antigravity CLI 不读令牌，由它自己查询，见 `agy`。
mod accounts;
mod agy;
mod plans;

pub(crate) use plans::Plan;

use crate::{
    connections::{Connections, MarketProxy},
    model::{Tool, cli_home::config_dir},
    provider::Managed,
};
use serde_json::Value;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const MAX_LOGIN: u64 = 1024 * 1024;
const MAX_REPLY: usize = 512 * 1024;

/// 决定查询哪个账号。字段变化即视为换了账号，旧结果不再沿用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Official {
        tool: Tool,
        home: Option<PathBuf>,
    },
    Plan {
        tool: Tool,
        plan: Plan,
        key: u64,
    },
    /// 供应商没有可查询额度的接口。
    Unsupported {
        tool: Tool,
    },
}

impl Target {
    /// 该 CLI 是否有额度来源。
    pub(crate) fn supported(tool: Tool) -> bool {
        matches!(
            tool,
            Tool::Claude
                | Tool::Codex
                | Tool::Agy
                | Tool::Gemini
                | Tool::Grok
                | Tool::Kimi
                | Tool::DeepSeek
        )
    }

    pub(crate) fn provider(tool: Tool, managed: Option<&Managed>) -> Self {
        let Some((managed, plan)) = managed.and_then(|m| Some((m, Plan::detect(&m.base_url)?)))
        else {
            return Self::Unsupported { tool };
        };
        let mut hash = DefaultHasher::new();
        managed.base_url.hash(&mut hash);
        for key in [managed.active_key(), managed.quota_key()] {
            key.map(|k| k.fingerprint()).hash(&mut hash);
        }
        Self::Plan {
            tool,
            plan,
            key: hash.finish(),
        }
    }

    pub(crate) fn tool(&self) -> Tool {
        match self {
            Self::Official { tool, .. } | Self::Plan { tool, .. } | Self::Unsupported { tool } => {
                *tool
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Period {
    FiveHour,
    Week,
    ModelWeek(String),
    Month,
    Hours(i64),
    /// 周期长短未知的总额度。
    Credits,
    /// 各模型分开计量，没有给出周期。
    Model(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tier {
    /// 同一账号下分开计量的模型组。
    pub group: Option<&'static str>,
    pub period: Period,
    /// 已用百分比。
    pub used: f64,
    /// Unix 秒。
    pub resets: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Report {
    pub tiers: Vec<Tier>,
    pub plan: Option<String>,
    pub credits: Option<f64>,
    pub extra: Option<f64>,
    /// 按量付费的余额：币种与金额。
    pub balances: Vec<(String, f64)>,
    pub bonus: Vec<(String, f64)>,
    /// CLI 自带配置指向的服务商。
    pub source: Option<&'static str>,
}

impl Report {
    fn new(tiers: Vec<Tier>) -> Result<Self, Failure> {
        if tiers.is_empty() {
            return Err(Failure::Format);
        }
        Ok(Self {
            tiers,
            ..Default::default()
        })
    }

    fn balance(balances: Vec<(String, f64)>) -> Result<Self, Failure> {
        if balances.is_empty() {
            return Err(Failure::Format);
        }
        Ok(Self {
            balances,
            ..Default::default()
        })
    }

    /// 信息栏只放首个模型组的 5 小时和每周；没有这两档的套餐显示最前面的窗口。
    pub(crate) fn main(&self) -> Vec<&Tier> {
        let main = self
            .tiers
            .iter()
            .filter(|t| Some(t.group) == self.tiers.first().map(|first| first.group))
            .filter(|t| matches!(t.period, Period::FiveHour | Period::Week))
            .collect::<Vec<_>>();
        if main.is_empty() {
            let models =
                matches!(self.tiers.first(), Some(t) if matches!(t.period, Period::Model(_)));
            self.tiers.iter().take(1 + usize::from(models)).collect()
        } else {
            main
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    SignedOut,
    /// 令牌过期，但 CLI 下次运行会自行刷新。
    Pending,
    Expired,
    /// 接口拒绝了凭据。
    Denied,
    NoPlan,
    /// 当前 API 地址没有可查询的额度。
    Unsupported,
    /// 还需要专供额度查询的凭据。
    NeedKey(Plan),
    Key,
    Proxy,
    Http(u16),
    Format,
    Network,
    /// 以下仅用于 Antigravity CLI。
    Missing,
    Outdated,
    Gateway,
    /// 运行失败、超时或未登录，agy 没有给出可区分的原因。
    Cli,
}

impl Failure {
    /// 临时性失败沿用同一账号的上次结果。
    fn transient(&self) -> bool {
        matches!(
            self,
            Self::Pending | Self::Proxy | Self::Http(_) | Self::Format | Self::Network | Self::Cli
        )
    }
}

pub(crate) struct Outcome {
    /// 登录凭据的指纹，用来识别账号切换。仅存于内存。
    account: Option<u64>,
    pub result: Result<Report, Failure>,
}

#[cfg(test)]
impl Outcome {
    pub(crate) fn failed(failure: Failure) -> Self {
        Self {
            account: None,
            result: Err(failure),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Quota {
    account: Option<u64>,
    /// 最近一次成功的结果和时间（Unix 秒）。
    pub report: Option<(Report, i64)>,
    pub failure: Option<Failure>,
}

impl Quota {
    pub(crate) fn update(last: Option<Self>, outcome: Outcome, now: i64) -> Self {
        let Outcome { account, result } = outcome;
        match result {
            Ok(report) => Self {
                account,
                report: Some((report, now)),
                failure: None,
            },
            Err(failure) => Self {
                account,
                report: last
                    .filter(|last| failure.transient() && last.account == account)
                    .and_then(|last| last.report),
                failure: Some(failure),
            },
        }
    }

    /// 上次查询后已有窗口重置，百分比不再准确。查询失败后按正常间隔重试，不连续请求。
    pub(crate) fn rolled_over(&self, now: i64) -> bool {
        self.failure.is_none()
            && self.report.as_ref().is_some_and(|(report, at)| {
                report
                    .tiers
                    .iter()
                    .filter_map(|t| t.resets)
                    .any(|reset| *at < reset && reset <= now)
            })
    }
}

struct Login {
    token: Zeroizing<String>,
    account: Option<String>,
    plan: Option<String>,
}

/// 阻塞调用，只能在后台线程执行。
pub(crate) fn query(
    target: &Target,
    provider: Option<&Managed>,
    connections: &Connections,
) -> Outcome {
    let proxy = &connections.market_proxy();
    match target {
        Target::Official {
            tool: Tool::Agy, ..
        } => Outcome {
            account: None,
            result: agy::query(connections),
        },
        Target::Official {
            tool: tool @ (Tool::Claude | Tool::Codex),
            home,
        } => {
            let dir = config_dir(*tool, home.as_deref());
            if let Some(native) = dir.as_deref().and_then(|dir| accounts::native(*tool, dir)) {
                return third_party(&native, proxy);
            }
            let login = dir
                .ok_or(Failure::SignedOut)
                .and_then(|dir| read_login(*tool, &dir));
            let (login, usable) = match login {
                Ok(login) => login,
                Err(failure) => {
                    return Outcome {
                        account: None,
                        result: Err(failure),
                    };
                }
            };
            let account = Some(fingerprint(
                login.account.as_deref().unwrap_or(&login.token),
            ));
            let result = usable.and_then(|()| official(*tool, &login, proxy));
            Outcome { account, result }
        }
        Target::Official { tool, .. } => accounts::query(*tool, proxy),
        Target::Unsupported { .. } => Outcome {
            account: None,
            result: Err(Failure::Unsupported),
        },
        Target::Plan { tool, plan, key } => {
            let result = provider.ok_or(Failure::Key).and_then(|managed| {
                let secret = managed.unlock(*tool).map_err(|_| Failure::Key)?;
                let extra = managed
                    .quota_key()
                    .map(|key| managed.unlock_key(*tool, key))
                    .transpose()
                    .map_err(|_| Failure::Key)?;
                let extra = extra.as_ref().map(|s| s.as_str());
                plan.fetch(&managed.base_url, &secret, extra, proxy)
            });
            Outcome {
                account: Some(*key),
                result,
            }
        }
    }
}

/// CLI 自己的配置指向第三方时，按服务商查询。
fn third_party(native: &accounts::Native, proxy: &MarketProxy) -> Outcome {
    let key = native.key.as_ref().map(|k| k.as_str());
    let result = Plan::detect(&native.base_url)
        .ok_or(Failure::Unsupported)
        .and_then(|plan| {
            let key = key.ok_or(Failure::Key)?;
            let mut report = plan.fetch(&native.base_url, key, None, proxy)?;
            report.source = Some(plan.label());
            Ok(report)
        });
    Outcome {
        account: key.map(|key| fingerprint(&format!("{}\n{key}", native.base_url))),
        result,
    }
}

fn official(tool: Tool, login: &Login, proxy: &MarketProxy) -> Result<Report, Failure> {
    let auth = ["Authorization: Bearer ", login.token.as_str()];
    if tool == Tool::Claude {
        let headers = headers(&auth, "anthropic-beta: oauth-2025-04-20\r\n")?;
        let body = get("https://api.anthropic.com/api/oauth/usage", headers, proxy)?;
        let mut report = claude(&body)?;
        report.plan = login.plan.clone();
        return Ok(report);
    }
    let mut extra = "User-Agent: codex-cli\r\n".to_owned();
    if let Some(id) = login.account.as_deref().filter(|id| printable(id)) {
        extra.push_str(&format!("ChatGPT-Account-Id: {id}\r\n"));
    }
    codex(&get(
        "https://chatgpt.com/backend-api/wham/usage",
        headers(&auth, &extra)?,
        proxy,
    )?)
}

fn fingerprint(value: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

fn printable(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_graphic())
}

fn headers(auth: &[&str; 2], extra: &str) -> Result<Zeroizing<String>, Failure> {
    request_headers(auth, "application/json", extra)
}

fn request_headers(
    auth: &[&str; 2],
    accept: &str,
    extra: &str,
) -> Result<Zeroizing<String>, Failure> {
    // 令牌来自外部文件，先排除会拆出额外请求头的字符。
    if !printable(auth[1]) {
        return Err(Failure::Denied);
    }
    // 一次分配够，避免扩容时在内存里留下令牌副本。
    let size = auth[0].len() + auth[1].len() + accept.len() + extra.len() + 16;
    let mut text = Zeroizing::new(String::with_capacity(size));
    for part in [auth[0], auth[1], "\r\nAccept: ", accept, "\r\n", extra] {
        text.push_str(part);
    }
    Ok(text)
}

fn get(url: &str, headers: Zeroizing<String>, proxy: &MarketProxy) -> Result<Value, Failure> {
    let reply = fetch(url, headers, None, proxy)?;
    serde_json::from_slice(&reply).map_err(|_| Failure::Format)
}

fn post_empty(
    url: &str,
    headers: Zeroizing<String>,
    proxy: &MarketProxy,
) -> Result<Value, Failure> {
    let reply = fetch(url, headers, Some(&[]), proxy)?;
    serde_json::from_slice(&reply).map_err(|_| Failure::Format)
}

fn fetch(
    url: &str,
    headers: Zeroizing<String>,
    body: Option<&[u8]>,
    proxy: &MarketProxy,
) -> Result<Zeroizing<Vec<u8>>, Failure> {
    crate::online::quota_request(proxy, url, headers, body, MAX_REPLY).map_err(|e| {
        use crate::online::ReleaseFetchError as E;
        match e {
            E::HttpStatus(401 | 403) => Failure::Denied,
            E::HttpStatus(code) => Failure::Http(code),
            E::ProxyInvalid => Failure::Proxy,
            _ => Failure::Network,
        }
    })
}

fn read_file(path: &Path) -> Result<Zeroizing<Vec<u8>>, Failure> {
    use std::io::Read;
    let mut data = Zeroizing::new(Vec::new());
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_LOGIN).read_to_end(&mut data))
        .map_err(|_| Failure::SignedOut)?;
    Ok(data)
}

fn read_login(tool: Tool, dir: &Path) -> Result<(Login, Result<(), Failure>), Failure> {
    let file = if tool == Tool::Claude {
        ".credentials.json"
    } else {
        "auth.json"
    };
    let data = read_file(&dir.join(file))?;
    if tool == Tool::Claude {
        claude_login(&data, jiff::Timestamp::now().as_second())
    } else {
        codex_login(&data).map(|login| (login, Ok(())))
    }
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn claude_login(data: &[u8], now: i64) -> Result<(Login, Result<(), Failure>), Failure> {
    let root: Value = serde_json::from_slice(data).map_err(|_| Failure::SignedOut)?;
    let entry = root
        .get("claudeAiOauth")
        .or_else(|| root.get("claude.ai_oauth"))
        .ok_or(Failure::SignedOut)?;
    let token = text(&entry["accessToken"]).ok_or(Failure::SignedOut)?;
    let past = |field: &str| timestamp(&entry[field]).is_some_and(|at| at <= now);
    let usable = if !past("expiresAt") {
        Ok(())
    } else if text(&entry["refreshToken"]).is_some() && !past("refreshTokenExpiresAt") {
        Err(Failure::Pending)
    } else {
        Err(Failure::Expired)
    };
    let login = Login {
        token: Zeroizing::new(token),
        account: None,
        plan: text(&entry["subscriptionType"]).map(|p| title(&p)),
    };
    Ok((login, usable))
}

fn codex_login(data: &[u8]) -> Result<Login, Failure> {
    let root: Value = serde_json::from_slice(data).map_err(|_| Failure::SignedOut)?;
    // API Key 登录没有套餐额度。
    if root["auth_mode"].as_str() != Some("chatgpt") {
        return Err(Failure::SignedOut);
    }
    let tokens = &root["tokens"];
    let token = text(&tokens["access_token"]).ok_or(Failure::SignedOut)?;
    Ok(Login {
        token: Zeroizing::new(token),
        account: text(&tokens["account_id"]),
        plan: None,
    })
}

/// ISO 8601，或秒、毫秒时间戳。
fn timestamp(value: &Value) -> Option<i64> {
    if let Some(s) = value.as_str() {
        return s
            .parse::<jiff::Timestamp>()
            .ok()
            .map(|t| t.as_second())
            .or_else(|| s.parse().ok().and_then(seconds));
    }
    seconds(
        value
            .as_i64()
            .or_else(|| value.as_f64().map(|n| n as i64))?,
    )
}

fn seconds(n: i64) -> Option<i64> {
    let n = if n >= 1_000_000_000_000 { n / 1000 } else { n };
    (n > 0 && jiff::Timestamp::from_second(n).is_ok()).then_some(n)
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n: &f64| n.is_finite())
}

fn tier(period: Period, used: f64, resets: &Value) -> Tier {
    Tier {
        group: None,
        period,
        used: used.max(0.),
        resets: timestamp(resets),
    }
}

fn title(raw: &str) -> String {
    raw.split(['_', '-', ' '])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn claude(body: &Value) -> Result<Report, Failure> {
    let window = |key: &str, period| {
        let entry = &body[key];
        number(&entry["utilization"]).map(|used| tier(period, used, &entry["resets_at"]))
    };
    let mut tiers = [
        window("five_hour", Period::FiveHour),
        window("seven_day", Period::Week),
        window("seven_day_opus", Period::ModelWeek("Opus".into())),
        window("seven_day_sonnet", Period::ModelWeek("Sonnet".into())),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    // 新版接口把模型专属周限额放在 limits[]，同一模型以这里为准。
    for limit in body["limits"].as_array().into_iter().flatten() {
        let scope = &limit["scope"];
        if limit["kind"] != "weekly_scoped"
            || limit["group"] != "weekly"
            || text(&scope["surface"]).is_some()
        {
            continue;
        }
        let (Some(name), Some(used)) = (
            text(&scope["model"]["display_name"]),
            number(&limit["percent"]),
        ) else {
            continue;
        };
        tiers.retain(
            |t| !matches!(&t.period, Period::ModelWeek(old) if old.eq_ignore_ascii_case(&name)),
        );
        tiers.push(tier(Period::ModelWeek(name), used, &limit["resets_at"]));
    }
    let mut report = Report::new(tiers)?;
    let extra = &body["extra_usage"];
    if extra["is_enabled"] == true {
        report.extra = number(&extra["utilization"]);
    }
    Ok(report)
}

fn codex(body: &Value) -> Result<Report, Failure> {
    let limits = &body["rate_limit"];
    let tiers = ["primary_window", "secondary_window"]
        .into_iter()
        .filter_map(|key| {
            let entry = &limits[key];
            let used = number(&entry["used_percent"])?;
            let period = match entry["limit_window_seconds"].as_i64()? {
                18_000 => Period::FiveHour,
                604_800 => Period::Week,
                n => Period::Hours(n / 3600),
            };
            // 未使用时窗口尚未开始，接口给出的只是占位时间。
            let resets = if used > 0. {
                &entry["reset_at"]
            } else {
                &Value::Null
            };
            Some(tier(period, used, resets))
        })
        .collect();
    let mut report = Report::new(tiers)?;
    report.plan = text(&body["plan_type"]).and_then(|p| codex_plan(&p));
    let credits = &body["credits"];
    if credits["has_credits"] == true && credits["unlimited"] != true {
        report.credits = number(&credits["balance"]);
    }
    Ok(report)
}

fn codex_plan(raw: &str) -> Option<String> {
    let plan = raw.to_ascii_lowercase();
    Some(
        match plan.as_str() {
            "unknown" => return None,
            "prolite" => "Pro 100",
            "pro" => "Pro 200",
            "promax" => "Pro 500",
            "team" | "self_serve_business_usage_based" => "Business",
            "self_serve_business_prolite" => "Business Premium",
            "business" | "ent26" => "Enterprise",
            p if p.starts_with("enterprise") => "Enterprise",
            _ => return Some(title(&plan)),
        }
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn brief(tiers: &[Tier]) -> Vec<(Period, i64, Option<i64>)> {
        tiers
            .iter()
            .map(|t| (t.period.clone(), t.used.round() as i64, t.resets))
            .collect()
    }

    #[test]
    fn claude_reads_both_windows_and_prefers_scoped_model_limits() {
        let report = claude(&json!({
            "five_hour": {"utilization": 28.4, "resets_at": "2026-12-27T10:00:00.5+00:00"},
            "seven_day": {"utilization": 36, "resets_at": null},
            "seven_day_opus": {"utilization": 5, "resets_at": null},
            "seven_day_sonnet": null,
            "limits": [
                {"kind":"weekly_scoped","group":"weekly","percent":61,
                 "resets_at":"2026-12-30T00:00:00Z",
                 "scope":{"model":{"display_name":"opus"},"surface":null}},
                {"kind":"weekly_scoped","group":"weekly","percent":99,
                 "scope":{"model":{"display_name":"Opus"},"surface":"cowork"}},
                {"kind":"session","group":"session","percent":28}
            ],
            "extra_usage": {"is_enabled": true, "utilization": 12.5}
        }))
        .unwrap();
        assert_eq!(
            brief(&report.tiers),
            [
                (Period::FiveHour, 28, Some(1_798_365_600)),
                (Period::Week, 36, None),
                (Period::ModelWeek("opus".into()), 61, Some(1_798_588_800)),
            ]
        );
        assert_eq!(report.main().len(), 2);
        assert_eq!(report.extra, Some(12.5));
        assert_eq!(claude(&json!({"error": {}})), Err(Failure::Format));
    }

    #[test]
    fn codex_names_windows_by_length_and_hides_placeholder_resets() {
        let report = codex(&json!({
            "plan_type": "prolite",
            "rate_limit": {
                "primary_window": {"used_percent": 0, "limit_window_seconds": 18000, "reset_at": 1798365600},
                "secondary_window": {"used_percent": 42, "limit_window_seconds": 604800, "reset_at": 1798588800}
            },
            "credits": {"has_credits": true, "unlimited": false, "balance": "12.5"}
        }))
        .unwrap();
        assert_eq!(
            brief(&report.tiers),
            [
                (Period::FiveHour, 0, None),
                (Period::Week, 42, Some(1_798_588_800))
            ]
        );
        assert_eq!(report.plan.as_deref(), Some("Pro 100"));
        assert_eq!(report.credits, Some(12.5));
        // 免费套餐只有 30 天窗口，且会放在 primary。
        let free = codex(&json!({"plan_type":"free","rate_limit":{"primary_window":
            {"used_percent": 7, "limit_window_seconds": 2592000, "reset_at": 1798588800},
            "secondary_window": null}}))
        .unwrap();
        assert_eq!(free.main()[0].period, Period::Hours(720));
    }

    #[test]
    fn login_state_distinguishes_refreshable_expired_and_api_key() {
        let read = |expires: Value, refresh: &str| {
            let data = json!({"claudeAiOauth": {"accessToken": "a", "refreshToken": refresh,
                "expiresAt": expires, "subscriptionType": "max"}});
            claude_login(data.to_string().as_bytes(), 1000).map(|(login, usable)| {
                assert_eq!(login.plan.as_deref(), Some("Max"));
                usable
            })
        };
        // 毫秒与秒都要认得。
        assert_eq!(read(json!(1_900_000_000_000i64), "r"), Ok(Ok(())));
        assert_eq!(read(json!(999), "r"), Ok(Err(Failure::Pending)));
        assert_eq!(read(json!(999), ""), Ok(Err(Failure::Expired)));
        let codex = |v: Value| codex_login(v.to_string().as_bytes()).map(|l| l.account);
        assert_eq!(
            codex(json!({"auth_mode":"apikey","OPENAI_API_KEY":"k"})),
            Err(Failure::SignedOut)
        );
        assert_eq!(
            codex(json!({"auth_mode":"chatgpt","tokens":{"access_token":"t","account_id":"x"}})),
            Ok(Some("x".into()))
        );
        assert_eq!(
            read_login(Tool::Codex, tempfile::tempdir().unwrap().path()).err(),
            Some(Failure::SignedOut)
        );
    }

    #[test]
    fn transient_failures_keep_only_the_same_account() {
        let good = |account| Outcome {
            account: Some(account),
            result: Report::new(vec![Tier {
                group: None,
                period: Period::FiveHour,
                used: 1.,
                resets: Some(200),
            }]),
        };
        let bad = |account, failure| Outcome {
            account: Some(account),
            result: Err(failure),
        };
        let first = Quota::update(None, good(1), 100);
        assert!(!first.rolled_over(199) && first.rolled_over(200));
        let kept = Quota::update(Some(first.clone()), bad(1, Failure::Network), 150);
        assert_eq!(kept.report.as_ref().unwrap().1, 100);
        assert_eq!(kept.failure, Some(Failure::Network));
        for outcome in [bad(2, Failure::Network), bad(1, Failure::Denied)] {
            assert!(
                Quota::update(Some(first.clone()), outcome, 150)
                    .report
                    .is_none()
            );
        }
    }

    /// 记录一次请求的原文，并回复空对象。
    #[cfg(windows)]
    fn capture() -> (url::Url, std::thread::JoinHandle<Vec<u8>>) {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/usage?a=b%20c", server.local_addr().unwrap());
        let seen = std::thread::spawn(move || {
            let mut stream = server.accept().unwrap().0;
            let (mut data, mut buffer) = (Vec::new(), [0; 1024]);
            loop {
                let count = stream.read(&mut buffer).unwrap();
                assert!(count > 0);
                data.extend_from_slice(&buffer[..count]);
                let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
                    continue;
                };
                let head = String::from_utf8_lossy(&data[..end]).to_lowercase();
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .map_or(0, |n| n.parse().unwrap());
                if data.len() >= end + 4 + length {
                    break;
                }
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .unwrap();
            data
        });
        (url::Url::parse(&url).unwrap(), seen)
    }

    #[cfg(windows)]
    #[test]
    fn both_transports_send_the_same_headers_and_bodies() {
        for request in [
            crate::platform::online::request,
            crate::platform::curl::request,
        ] {
            for body in [
                None,
                Some(&b""[..]),
                Some(b"{\"project\":\"a\\\"b\"}"),
                Some(&[0; 5]),
            ] {
                let headers = request_headers(
                    &["Authorization: Bearer ", "test"],
                    "*/*",
                    "User-Agent: codex-cli\r\nx-client-bundle-id:\r\n\
                     Content-Type: application/grpc-web+proto\r\n",
                )
                .unwrap();
                let (url, seen) = capture();
                request(&url, headers, 1024, false, body, &|| true, None).unwrap();
                let seen = seen.join().unwrap();
                let end = seen.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                let head = String::from_utf8(seen[..end].to_vec()).unwrap();
                let method = if body.is_some() { "POST" } else { "GET" };
                assert!(
                    head.starts_with(&format!("{method} /usage?a=b%20c HTTP/")),
                    "{head}"
                );
                for line in [
                    "Authorization: Bearer test\r\n",
                    "User-Agent: codex-cli\r\n",
                    "Accept: */*\r\n",
                    "Content-Type: application/grpc-web+proto\r\n",
                ] {
                    assert_eq!(head.matches(line).count(), 1, "{head}");
                }
                assert!(
                    head.to_lowercase().contains("x-client-bundle-id:"),
                    "{head}"
                );
                assert!(!head.contains("CLI-Manager"), "{head}");
                assert_eq!(&seen[end..], body.unwrap_or_default());
            }
        }
    }

    #[test]
    fn providers_are_told_apart_by_address_and_keys() {
        let managed = |url: &str| {
            let mut managed = Managed::new(Tool::Claude);
            managed.base_url = url.into();
            managed
        };
        let target = |url: &str| Target::provider(Tool::Claude, Some(&managed(url)));
        let unsupported = Target::Unsupported { tool: Tool::Claude };
        assert_eq!(target("https://relay.example.com/v1"), unsupported);
        assert_eq!(Target::provider(Tool::Claude, None), unsupported);
        let first = target("https://api.deepseek.com/anthropic");
        assert!(matches!(
            first,
            Target::Plan {
                plan: Plan::DeepSeek,
                ..
            }
        ));
        assert_ne!(first, target("https://api.deepseek.com/v1"));
        let result = query(&unsupported, None, &Connections::default()).result;
        assert_eq!(result, Err(Failure::Unsupported));
    }
}
