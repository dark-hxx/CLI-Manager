//! 套餐额度：官方订阅和编程套餐的 5 小时、每周窗口。
//! 接口、字段含义与窗口归类移植自 cc-switch（MIT，Copyright (c) 2025 Jason Young）。
//! 只读取 CLI 已有的登录信息，不刷新令牌、不写回，也不记录令牌和响应正文。
//! Antigravity CLI 不读令牌，由它自己查询，见 `agy`。
mod agy;

use crate::{
    connections::{Connections, MarketProxy},
    model::{Tool, cli_home::config_dir},
    provider::Managed,
};
use serde_json::Value;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
};
use url::Url;
use zeroize::Zeroizing;

const MAX_LOGIN: u64 = 1024 * 1024;
const MAX_REPLY: usize = 512 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    KimiCn,
    KimiGlobal,
    ZhipuCn,
    ZhipuGlobal,
    MiniMaxCn,
    MiniMaxGlobal,
    OpenCodeGo,
}

impl Plan {
    /// 只认套餐专用地址。按量付费入口没有额度窗口，不查询。
    pub(crate) fn detect(base_url: &str) -> Option<Self> {
        let url = Url::parse(base_url.trim()).ok()?;
        let host = url.host_str()?;
        let is = |name: &str| {
            host.strip_suffix(name)
                .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        };
        let path = url.path().to_ascii_lowercase();
        if path.starts_with("/coding") && is("api.kimi.com") {
            Some(Self::KimiCn)
        } else if path.starts_with("/coding") && is("api.kimi.ai") {
            Some(Self::KimiGlobal)
        } else if is("bigmodel.cn") {
            Some(Self::ZhipuCn)
        } else if is("api.z.ai") {
            Some(Self::ZhipuGlobal)
        } else if is("api.minimaxi.com") || is("api.minimax.cn") {
            Some(Self::MiniMaxCn)
        } else if is("api.minimax.io") {
            Some(Self::MiniMaxGlobal)
        } else if is("opencode.ai")
            && (path.starts_with("/zen/go") || path.starts_with("/inference/go"))
        {
            Some(Self::OpenCodeGo)
        } else {
            None
        }
    }

    // 额度地址固定，不拼接用户填写的地址，密钥只会发往套餐所属的服务商。
    fn endpoint(self) -> &'static str {
        match self {
            Self::KimiCn => "https://api.kimi.com/coding/v1/usages",
            Self::KimiGlobal => "https://api.kimi.ai/coding/v1/usages",
            Self::ZhipuCn => "https://open.bigmodel.cn/api/monitor/usage/quota/limit",
            Self::ZhipuGlobal => "https://api.z.ai/api/monitor/usage/quota/limit",
            Self::MiniMaxCn => "https://api.minimaxi.com/v1/api/openplatform/coding_plan/remains",
            Self::MiniMaxGlobal => "https://api.minimax.io/v1/api/openplatform/coding_plan/remains",
            Self::OpenCodeGo => "https://opencode.ai/zen/go/v1/usage",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::KimiCn | Self::KimiGlobal => "Kimi",
            Self::ZhipuCn | Self::ZhipuGlobal => "GLM",
            Self::MiniMaxCn | Self::MiniMaxGlobal => "MiniMax",
            Self::OpenCodeGo => "OpenCode Go",
        }
    }

    fn parse(self, body: &Value) -> Result<Report, Failure> {
        let tiers = match self {
            Self::KimiCn | Self::KimiGlobal => kimi(body),
            Self::ZhipuCn | Self::ZhipuGlobal => zhipu(body)?,
            Self::MiniMaxCn | Self::MiniMaxGlobal => minimax(body)?,
            Self::OpenCodeGo => opencode_go(body),
        };
        Report::new(tiers)
    }
}

/// 决定查询哪个账号。字段变化即视为换了账号，旧结果不再沿用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Official { tool: Tool, home: Option<PathBuf> },
    Plan { tool: Tool, plan: Plan, key: u64 },
}

impl Target {
    pub(crate) fn new(tool: Tool, home: Option<PathBuf>, provider: Option<&Managed>) -> Self {
        if let Some(managed) = provider
            && let Some(plan) = Plan::detect(&managed.base_url)
        {
            let mut hash = DefaultHasher::new();
            managed.base_url.hash(&mut hash);
            managed
                .active_key()
                .map(|k| k.fingerprint())
                .hash(&mut hash);
            return Self::Plan {
                tool,
                plan,
                key: hash.finish(),
            };
        }
        Self::Official { tool, home }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Period {
    FiveHour,
    Week,
    ModelWeek(String),
    Hours(i64),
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

    /// 信息栏只放首个模型组的 5 小时和每周；没有这两档的套餐显示最前面的窗口。
    pub(crate) fn main(&self) -> Vec<&Tier> {
        let main = self
            .tiers
            .iter()
            .filter(|t| t.group == self.tiers[0].group)
            .filter(|t| matches!(t.period, Period::FiveHour | Period::Week))
            .collect::<Vec<_>>();
        if main.is_empty() {
            self.tiers.iter().take(1).collect()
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
        Target::Official { tool, home } => {
            let login = config_dir(*tool, home.as_deref())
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
        Target::Plan { tool, plan, key } => {
            let result = provider
                .and_then(|m| m.unlock(*tool).ok())
                .ok_or(Failure::Key)
                .and_then(|secret| {
                    let headers = if matches!(plan, Plan::ZhipuCn | Plan::ZhipuGlobal) {
                        // 智谱的额度接口不带 Bearer 前缀。
                        headers(
                            &["Authorization: ", &secret],
                            "Accept-Language: en-US,en\r\n",
                        )?
                    } else {
                        headers(&["Authorization: Bearer ", &secret], "")?
                    };
                    plan.parse(&get(plan.endpoint(), headers, proxy)?)
                });
            Outcome {
                account: Some(*key),
                result,
            }
        }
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
    // 令牌来自外部文件，先排除会拆出额外请求头的字符。
    if !printable(auth[1]) {
        return Err(Failure::Denied);
    }
    let mut text = Zeroizing::new(String::with_capacity(auth[1].len() + extra.len() + 80));
    for part in [auth[0], auth[1], "\r\nAccept: application/json\r\n", extra] {
        text.push_str(part);
    }
    Ok(text)
}

fn get(url: &str, headers: Zeroizing<String>, proxy: &MarketProxy) -> Result<Value, Failure> {
    let body = crate::online::quota_get(proxy, url, headers, MAX_REPLY).map_err(|e| {
        use crate::online::ReleaseFetchError as E;
        match e {
            E::HttpStatus(401 | 403) => Failure::Denied,
            E::HttpStatus(code) => Failure::Http(code),
            E::ProxyInvalid => Failure::Proxy,
            _ => Failure::Network,
        }
    })?;
    serde_json::from_slice(&body).map_err(|_| Failure::Format)
}

fn read_login(tool: Tool, dir: &std::path::Path) -> Result<(Login, Result<(), Failure>), Failure> {
    use std::io::Read;
    let file = if tool == Tool::Claude {
        ".credentials.json"
    } else {
        "auth.json"
    };
    let mut data = Zeroizing::new(Vec::new());
    std::fs::File::open(dir.join(file))
        .and_then(|f| f.take(MAX_LOGIN).read_to_end(&mut data))
        .map_err(|_| Failure::SignedOut)?;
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

fn kimi(body: &Value) -> Vec<Tier> {
    let counted = |entry: &Value, period| {
        let limit = number(&entry["limit"]).filter(|n| *n > 0.)?;
        let left = number(&entry["remaining"])?;
        Some(tier(
            period,
            (limit - left) / limit * 100.,
            &entry["resetTime"],
        ))
    };
    let ratio = |key: &str, period| {
        let entry = &body["usages"][key];
        number(&entry["used_ratio"]).map(|n| tier(period, n * 100., &entry["reset_time"]))
    };
    // 旧套餐返回次数，新套餐只有比例；次数存在时以它为准。
    let five = body["limits"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|v| counted(&v["detail"], Period::FiveHour))
        .or_else(|| ratio("limit_5h", Period::FiveHour));
    let week = counted(&body["usage"], Period::Week).or_else(|| ratio("limit_7d", Period::Week));
    five.into_iter().chain(week).collect()
}

fn zhipu(body: &Value) -> Result<Vec<Tier>, Failure> {
    if body["success"] == false {
        return Err(
            if matches!(number(&body["code"]), Some(401. | 1000.0..=1004.0)) {
                Failure::Denied
            } else {
                Failure::NoPlan
            },
        );
    }
    let (mut five, mut week, mut rest) = (None, None, Vec::new());
    for item in body["data"]["limits"].as_array().into_iter().flatten() {
        let kind = item["type"].as_str().unwrap_or_default();
        if !["TOKENS_LIMIT", "CREDIT_LIMIT"]
            .iter()
            .any(|k| k.eq_ignore_ascii_case(kind))
        {
            continue;
        }
        let Some(used) = number(&item["percentage"]) else {
            continue;
        };
        let entry = (used, item["nextResetTime"].clone());
        // 周期末尾，每周窗口可能比 5 小时窗口先重置，不能按时间先后判断。
        match item["unit"].as_i64() {
            Some(3) if five.is_none() => five = Some(entry),
            Some(6) if week.is_none() => week = Some(entry),
            _ => rest.push(entry),
        }
    }
    // 旧套餐没有 unit：0% 的 5 小时窗口可能不带重置时间，排在最前。
    rest.sort_by_key(|(_, reset)| timestamp(reset));
    for entry in rest {
        if five.is_none() {
            five = Some(entry);
        } else if week.is_none() {
            week = Some(entry);
        }
    }
    Ok([(Period::FiveHour, five), (Period::Week, week)]
        .into_iter()
        .filter_map(|(period, entry)| entry.map(|(used, reset)| tier(period, used, &reset)))
        .collect())
}

fn minimax(body: &Value) -> Result<Vec<Tier>, Failure> {
    match body["base_resp"]["status_code"].as_i64() {
        None | Some(0) => {}
        Some(1004 | 2049) => return Err(Failure::Denied),
        Some(_) => return Err(Failure::NoPlan),
    }
    let Some(item) = body["model_remains"]
        .as_array()
        .and_then(|items| items.iter().find(|v| v["model_name"] == "general"))
    else {
        return Ok(Vec::new());
    };
    // 接口给出的是剩余百分比。
    let window = |left: &str, reset: &str, period| {
        number(&item[left]).map(|left| tier(period, 100. - left, &item[reset]))
    };
    let mut tiers = Vec::new();
    tiers.extend(window(
        "current_interval_remaining_percent",
        "end_time",
        Period::FiveHour,
    ));
    // 1 正常，2 已用尽，3 表示没有每周限额。
    if matches!(item["current_weekly_status"].as_i64(), Some(1 | 2)) {
        tiers.extend(window(
            "current_weekly_remaining_percent",
            "weekly_end_time",
            Period::Week,
        ));
    }
    Ok(tiers)
}

fn opencode_go(body: &Value) -> Vec<Tier> {
    [
        ("rolling", Period::FiveHour),
        ("weekly", Period::Week),
        ("monthly", Period::Hours(720)),
    ]
    .into_iter()
    .filter_map(|(key, period)| {
        let entry = &body["usage"][key];
        let used = number(&entry["percent"])?;
        // 未使用时的重置时间是占位值。
        let resets = if used > 0. {
            &entry["resetsAt"]
        } else {
            &Value::Null
        };
        Some(tier(period, used, resets))
    })
    .collect()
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
    fn coding_plans_map_windows_from_counts_ratios_and_remaining() {
        assert_eq!(
            brief(&kimi(&json!({
                "limits": [{"detail": {"limit": "200", "remaining": "150", "resetTime": 1798365600}}],
                "usage": {"limit": 1000, "remaining": 100},
                "usages": {"limit_7d": {"used_ratio": 0}}
            }))),
            [
                (Period::FiveHour, 25, Some(1_798_365_600)),
                (Period::Week, 90, None)
            ]
        );
        assert_eq!(
            brief(&kimi(&json!({"usages": {"limit_5h": {"used_ratio": 0.5},
                "limit_7d": {"used_ratio": 0.08}}}))),
            [(Period::FiveHour, 50, None), (Period::Week, 8, None)]
        );
        // 每周窗口先重置时仍以 unit 为准。
        assert_eq!(
            brief(
                &zhipu(&json!({"success": true, "data": {"limits": [
                    {"type":"tokens_limit","unit":6,"percentage":80,"nextResetTime":1798365600000i64},
                    {"type":"TOKENS_LIMIT","unit":3,"percentage":10,"nextResetTime":1798588800000i64},
                    {"type":"TIME_LIMIT","unit":5,"percentage":99}
                ]}}))
                .unwrap()
            ),
            [
                (Period::FiveHour, 10, Some(1_798_588_800)),
                (Period::Week, 80, Some(1_798_365_600))
            ]
        );
        assert_eq!(
            zhipu(&json!({"success": false, "code": 500})),
            Err(Failure::NoPlan)
        );
        let minimax_reply = |status| {
            json!({"base_resp": {"status_code": 0}, "model_remains": [
                {"model_name": "video", "current_interval_remaining_percent": 1},
                {"model_name": "general", "current_interval_remaining_percent": 70,
                 "end_time": 1798365600000i64, "current_weekly_status": status,
                 "current_weekly_remaining_percent": 100}]})
        };
        assert_eq!(minimax(&minimax_reply(1)).unwrap().len(), 2);
        assert_eq!(
            brief(&minimax(&minimax_reply(3)).unwrap()),
            [(Period::FiveHour, 30, Some(1_798_365_600))]
        );
        assert_eq!(
            brief(&opencode_go(&json!({"usage": {
                "rolling": {"percent": 0, "resetsAt": "2026-12-27T10:00:00Z"},
                "weekly": {"percent": 64, "resetsAt": "2026-12-30T00:00:00Z"}}}))),
            [
                (Period::FiveHour, 0, None),
                (Period::Week, 64, Some(1_798_588_800))
            ]
        );
    }

    #[test]
    fn plans_match_exact_hosts_and_never_reuse_the_configured_address() {
        for (url, plan) in [
            ("https://api.kimi.com/coding/", Some(Plan::KimiCn)),
            ("https://api.kimi.ai/coding/v1", Some(Plan::KimiGlobal)),
            ("https://api.kimi.com/v1", None),
            (
                "https://open.bigmodel.cn/api/anthropic",
                Some(Plan::ZhipuCn),
            ),
            ("https://api.z.ai/api/anthropic", Some(Plan::ZhipuGlobal)),
            ("https://api.minimax.cn/anthropic", Some(Plan::MiniMaxCn)),
            ("https://opencode.ai/zen/go/v1", Some(Plan::OpenCodeGo)),
            ("https://opencode.ai/zen/v1", None),
            ("https://evilbigmodel.cn/", None),
            ("https://bigmodel.cn.example.com/", None),
            ("http://127.0.0.1:5000", None),
        ] {
            assert_eq!(Plan::detect(url), plan, "{url}");
            if let Some(plan) = plan {
                assert!(crate::online::quota_endpoint(plan.endpoint()));
            }
        }
        assert!(headers(&["Authorization: ", "a\r\nX: 1"], "").is_err());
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

    #[cfg(windows)]
    #[test]
    fn request_headers_replace_the_default_agent() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/usage", server.local_addr().unwrap());
        let seen = std::thread::spawn(move || {
            let mut stream = server.accept().unwrap().0;
            let (mut text, mut buffer) = (Vec::new(), [0; 1024]);
            while !text.ends_with(b"\r\n\r\n") {
                let count = stream.read(&mut buffer).unwrap();
                assert!(count > 0);
                text.extend_from_slice(&buffer[..count]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .unwrap();
            String::from_utf8(text).unwrap()
        });
        let headers = headers(
            &["Authorization: Bearer ", "test"],
            "User-Agent: codex-cli\r\n",
        )
        .unwrap();
        let url = url::Url::parse(&url).unwrap();
        crate::platform::online::request(&url, headers, 1024, false, None, &|| true, None).unwrap();
        let seen = seen.join().unwrap();
        assert!(seen.contains("User-Agent: codex-cli\r\n"), "{seen}");
        assert!(!seen.contains("CLI-Manager"), "{seen}");
        assert!(seen.contains("Authorization: Bearer test\r\n"), "{seen}");
    }
}
