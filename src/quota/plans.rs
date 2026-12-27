//! 供应商一侧的额度：编程套餐的时间窗口，以及按量付费账户的余额。
//! 接口、字段含义与签名方式移植自 cc-switch（MIT，Copyright (c) 2025 Jason Young）。
use super::{
    Failure, Period, Report, Tier, get, headers, number, post_empty, text, tier, timestamp,
};
use crate::connections::MarketProxy;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    KimiCn,
    KimiGlobal,
    ZhipuCn,
    ZhipuGlobal,
    MiniMaxCn,
    MiniMaxGlobal,
    OpenCodeGo,
    ZenMux,
    CommandCode,
    Volcengine,
    OllamaCloud,
    MimoTokens,
    // 以下只有账户余额。
    DeepSeek,
    StepFun,
    SiliconFlowCn,
    SiliconFlowGlobal,
    OpenRouter,
    Novita,
    Mimo,
}

impl Plan {
    /// 按 API 地址识别服务商。套餐与按量共用域名时再看路径。
    pub(crate) fn detect(base_url: &str) -> Option<Self> {
        let url = Url::parse(base_url.trim()).ok()?;
        let host = url.host_str()?;
        let is = |name: &str| {
            host.strip_suffix(name)
                .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        };
        let path = url.path().to_ascii_lowercase();
        let under = |prefixes: [&str; 2]| prefixes.iter().any(|p| path.starts_with(p));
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
        } else if is("opencode.ai") && under(["/zen/go", "/inference/go"]) {
            Some(Self::OpenCodeGo)
        } else if is("zenmux.ai") {
            Some(Self::ZenMux)
        } else if is("api.commandcode.ai")
            && (path == "/provider" || path.starts_with("/provider/"))
        {
            Some(Self::CommandCode)
        } else if is("volces.com") && under(["/api/plan", "/api/coding"]) {
            Some(Self::Volcengine)
        } else if is("ollama.com") {
            Some(Self::OllamaCloud)
        } else if is("token-plan-cn.xiaomimimo.com") {
            Some(Self::MimoTokens)
        } else if is("api.xiaomimimo.com") {
            Some(Self::Mimo)
        } else if is("api.deepseek.com") {
            Some(Self::DeepSeek)
        } else if is("api.stepfun.com") || is("api.stepfun.ai") {
            Some(Self::StepFun)
        } else if is("api.siliconflow.cn") {
            Some(Self::SiliconFlowCn)
        } else if is("api.siliconflow.com") {
            Some(Self::SiliconFlowGlobal)
        } else if is("openrouter.ai") {
            Some(Self::OpenRouter)
        } else if is("api.novita.ai") {
            Some(Self::Novita)
        } else {
            None
        }
    }

    // 额度地址固定，不拼接用户填写的地址，密钥只会发往所属的服务商。
    fn endpoint(self) -> &'static str {
        match self {
            Self::KimiCn => "https://api.kimi.com/coding/v1/usages",
            Self::KimiGlobal => "https://api.kimi.ai/coding/v1/usages",
            Self::ZhipuCn => "https://open.bigmodel.cn/api/monitor/usage/quota/limit",
            Self::ZhipuGlobal => "https://api.z.ai/api/monitor/usage/quota/limit",
            Self::MiniMaxCn => "https://api.minimaxi.com/v1/api/openplatform/coding_plan/remains",
            Self::MiniMaxGlobal => "https://api.minimax.io/v1/api/openplatform/coding_plan/remains",
            Self::OpenCodeGo => "https://opencode.ai/zen/go/v1/usage",
            Self::ZenMux => "https://zenmux.ai/api/v1/management/subscription/detail",
            Self::CommandCode => "https://api.commandcode.ai/alpha",
            Self::Volcengine => "https://open.volcengineapi.com/",
            Self::OllamaCloud => "https://ollama.com/api/balance",
            Self::MimoTokens => "https://token-plan-cn.xiaomimimo.com/v1/platform/token_plan",
            Self::DeepSeek => "https://api.deepseek.com/user/balance",
            Self::StepFun => "https://api.stepfun.com/v1/accounts",
            Self::SiliconFlowCn => "https://api.siliconflow.cn/v1/user/info",
            Self::SiliconFlowGlobal => "https://api.siliconflow.com/v1/user/info",
            Self::OpenRouter => "https://openrouter.ai/api/v1/credits",
            Self::Novita => "https://api.novita.ai/v3/user/balance",
            Self::Mimo => "https://api.xiaomimimo.com/v1/platform/balance",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::KimiCn | Self::KimiGlobal => "Kimi",
            Self::ZhipuCn | Self::ZhipuGlobal => "GLM",
            Self::MiniMaxCn | Self::MiniMaxGlobal => "MiniMax",
            Self::OpenCodeGo => "OpenCode Go",
            Self::ZenMux => "ZenMux",
            Self::CommandCode => "Command Code",
            Self::Volcengine => "Volcengine Ark",
            Self::OllamaCloud => "Ollama Cloud",
            Self::MimoTokens => "MiMo Token Plan",
            Self::DeepSeek => "DeepSeek",
            Self::StepFun => "StepFun",
            Self::SiliconFlowCn | Self::SiliconFlowGlobal => "SiliconFlow",
            Self::OpenRouter => "OpenRouter",
            Self::Novita => "Novita AI",
            Self::Mimo => "MiMo",
        }
    }

    /// `extra` 是专供额度查询的凭据，见 `Managed::quota_key`。
    pub(super) fn fetch(
        self,
        base_url: &str,
        key: &str,
        extra: Option<&str>,
        proxy: &MarketProxy,
    ) -> Result<Report, Failure> {
        match self {
            Self::ZhipuCn | Self::ZhipuGlobal => return self.fetch_zhipu(key, extra, proxy),
            Self::CommandCode => return self.fetch_command_code(key, proxy),
            Self::Volcengine => return fetch_volcengine(base_url, extra, proxy),
            _ => {}
        }
        // ZenMux 的套餐接口只认管理密钥，普通推理密钥会被拒绝。
        let key = extra.filter(|_| self == Self::ZenMux).unwrap_or(key);
        let headers = headers(&["Authorization: Bearer ", key], "")?;
        match get(self.endpoint(), headers, proxy) {
            Err(Failure::Denied) if self == Self::ZenMux && extra.is_none() => {
                Err(Failure::NeedKey(self))
            }
            reply => self.parse(&reply?),
        }
    }

    fn parse(self, body: &Value) -> Result<Report, Failure> {
        let tiers = match self {
            Self::KimiCn | Self::KimiGlobal => kimi(body),
            Self::ZhipuCn | Self::ZhipuGlobal => zhipu(body)?,
            Self::MiniMaxCn | Self::MiniMaxGlobal => minimax(body)?,
            Self::OpenCodeGo => opencode_go(body),
            Self::ZenMux => return zenmux(body),
            Self::OllamaCloud => ollama(body),
            Self::MimoTokens => mimo_plan(body),
            Self::CommandCode | Self::Volcengine => Vec::new(),
            _ => return self.balance(body),
        };
        Report::new(tiers)
    }

    fn balance(self, body: &Value) -> Result<Report, Failure> {
        let one = |currency: &str, amount: Option<f64>| {
            amount
                .map(|n| (currency.to_owned(), n))
                .into_iter()
                .collect()
        };
        Report::balance(match self {
            Self::DeepSeek => wallets(body, |v| number(&v["total_balance"])),
            // 冻结金额不能用于调用。
            Self::Mimo => wallets(body, |v| {
                Some(
                    number(&v["total_available"])?
                        - number(&v["frozen_balance"]).unwrap_or_default(),
                )
            }),
            Self::StepFun => one("CNY", number(&body["balance"])),
            Self::SiliconFlowCn => one("CNY", number(&body["data"]["totalBalance"])),
            Self::SiliconFlowGlobal => one("USD", number(&body["data"]["totalBalance"])),
            Self::OpenRouter => {
                let data = body.get("data").unwrap_or(body);
                let left = number(&data["total_credits"])
                    .zip(number(&data["total_usage"]))
                    .map(|(total, used)| total - used);
                one("USD", left)
            }
            // 单位是万分之一美元。
            Self::Novita => one("USD", number(&body["availableBalance"]).map(|n| n / 10000.)),
            _ => Vec::new(),
        })
    }

    fn fetch_zhipu(
        self,
        key: &str,
        extra: Option<&str>,
        proxy: &MarketProxy,
    ) -> Result<Report, Failure> {
        // 智谱的额度接口不带 Bearer 前缀。
        let auth = ["Authorization: ", key];
        const LANGUAGE: &str = "Accept-Language: en-US,en\r\n";
        if let Some(extra) = extra.filter(|_| self == Self::ZhipuCn) {
            let (org, project) = pair(extra).ok_or(Failure::NeedKey(self))?;
            let more = format!(
                "{LANGUAGE}bigmodel-organization: {org}\r\nbigmodel-project: {project}\r\n"
            );
            let url = format!("{}?type=2", self.endpoint());
            return self.parse(&get(&url, headers(&auth, &more)?, proxy)?);
        }
        let body = get(self.endpoint(), headers(&auth, LANGUAGE)?, proxy)?;
        if !zhipu_without_plan(&body) {
            return self.parse(&body);
        }
        let url = if self == Self::ZhipuCn {
            "https://open.bigmodel.cn/api/biz/account/query-customer-account-report"
        } else {
            "https://api.z.ai/api/biz/account/query-customer-account-report"
        };
        self.zhipu_balance(&get(url, headers(&auth, LANGUAGE)?, proxy)?)
    }

    fn zhipu_balance(self, body: &Value) -> Result<Report, Failure> {
        if body["success"] == false {
            return Err(Failure::NoPlan);
        }
        let data = body.get("data").filter(|d| d.is_object()).unwrap_or(body);
        let currency = if self == Self::ZhipuCn { "CNY" } else { "USD" };
        Report::balance(
            number(&data["availableBalance"])
                .or_else(|| number(&data["balance"]))
                .map(|n| (currency.to_owned(), n))
                .into_iter()
                .collect(),
        )
    }

    fn fetch_command_code(self, key: &str, proxy: &MarketProxy) -> Result<Report, Failure> {
        let ask = |path: &str, params: &[(&str, &str)]| {
            let query = params
                .iter()
                .map(|(name, value)| format!("{name}={}", encode(value)))
                .collect::<Vec<_>>()
                .join("&");
            let mark = if query.is_empty() { "" } else { "?" };
            get(
                &format!("{}/{path}{mark}{query}", self.endpoint()),
                headers(&["Authorization: Bearer ", key], "")?,
                proxy,
            )
        };
        let account = ask("whoami", &[("limits", "1")])?;
        let org = text(&account["org"]["id"]);
        let mut params = org
            .iter()
            .map(|id| ("orgId", id.as_str()))
            .collect::<Vec<_>>();
        let credits = ask("billing/credits", &params)?;
        let subscription = ask("billing/subscriptions", &params)?;
        let since = text(&subscription["data"]["currentPeriodStart"]);
        if let Some(since) = &since {
            params.insert(0, ("since", since));
        }
        command_code(&credits, &subscription, &ask("usage/summary", &params)?)
    }
}

fn encode(value: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const KEPT: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    utf8_percent_encode(value, KEPT).to_string()
}

/// “甲:乙”形式的凭据。
fn pair(value: &str) -> Option<(&str, &str)> {
    value
        .split_once(':')
        .filter(|(a, b)| super::printable(a) && super::printable(b))
}

/// 各币种的钱包。有余额时不列出空钱包。
fn wallets(body: &Value, amount: impl Fn(&Value) -> Option<f64>) -> Vec<(String, f64)> {
    let mut all = body["balance_infos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let currency = text(&v["currency"]).unwrap_or_else(|| "CNY".into());
            Some((currency, amount(v)?))
        })
        .collect::<Vec<_>>();
    if all.iter().any(|(_, n)| *n > 0.) {
        all.retain(|(_, n)| *n > 0.);
    }
    all
}

/// 账号存在但没有编程套餐，此时改查按量余额。
fn zhipu_without_plan(body: &Value) -> bool {
    if body["success"] != false {
        return false;
    }
    let message = body["msg"].as_str().unwrap_or_default().to_lowercase();
    let compact = message
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '_' | '-'))
        .collect::<String>();
    compact.contains("codingplan")
        && [
            "不存在",
            "没有",
            "未开通",
            "not exist",
            "not found",
            "not have",
            "doesn't have",
            "no coding plan",
            "not subscribed",
        ]
        .iter()
        .any(|word| message.contains(word))
}

fn zenmux(body: &Value) -> Result<Report, Failure> {
    if body["success"] != true {
        return Err(Failure::NoPlan);
    }
    let data = &body["data"];
    // 用量是 0–1 的比例，未使用时可能省略。
    let window = |key: &str, period| {
        let entry = data.get(key).filter(|v| v.is_object())?;
        let used = number(&entry["usage_percentage"]).unwrap_or_default();
        Some(tier(period, used * 100., &entry["resets_at"]))
    };
    let mut report = Report::new(
        [
            window("quota_5_hour", Period::FiveHour),
            window("quota_7_day", Period::Week),
        ]
        .into_iter()
        .flatten()
        .collect(),
    )?;
    report.plan = text(&data["plan"]["tier"]).map(|p| super::title(&p));
    Ok(report)
}

fn ollama(body: &Value) -> Vec<Tier> {
    let included = &body["included"];
    if let Some((left, total)) = number(&included["balance_usd"])
        .zip(number(&included["allowance_usd"]))
        .filter(|(_, total)| *total > 0.)
    {
        let used = (total - left).clamp(0., total) / total * 100.;
        return vec![tier(Period::Month, used, &included["period"]["until"])];
    }
    [("session", Period::FiveHour), ("weekly", Period::Week)]
        .into_iter()
        .filter_map(|(key, period)| {
            let entry = &included[key];
            let left = number(&entry["remaining_percent"])?;
            Some(tier(
                period,
                (100. - left).clamp(0., 100.),
                &entry["resets_at"],
            ))
        })
        .collect()
}

fn mimo_plan(body: &Value) -> Vec<Tier> {
    let quota = &body["quota"];
    let Some(total) = number(&quota["total_credits"]).filter(|n| *n > 0.) else {
        return Vec::new();
    };
    let Some(used) = number(&quota["used_credits"])
        .or_else(|| Some(total - number(&quota["remaining_credits"])?))
    else {
        return Vec::new();
    };
    // 套餐有月付和年付，周期长短不固定。截止时间不带时区，为 UTC。
    let end = &body["period"]["end_at"];
    let end = end
        .as_str()
        .and_then(|s| s.trim().parse::<jiff::civil::DateTime>().ok())
        .and_then(|t| t.to_zoned(jiff::tz::TimeZone::UTC).ok())
        .map(|t| t.timestamp().as_second())
        .or_else(|| timestamp(end));
    vec![tier(
        Period::Credits,
        (used / total * 100.).clamp(0., 100.),
        &json!(end),
    )]
}

fn command_code(credits: &Value, subscription: &Value, summary: &Value) -> Result<Report, Failure> {
    let root = credits.get("credits").ok_or(Failure::Format)?;
    let spent = number(&summary["totalCost"])
        .ok_or(Failure::Format)?
        .max(0.);
    let left = ["monthlyCredits", "purchasedCredits", "freeCredits"]
        .iter()
        .filter_map(|key| number(&root[*key]))
        .map(|n| n.max(0.))
        .sum::<f64>();
    let subscription = &subscription["data"];
    let limits = credits.get("windowLimits").unwrap_or(&root["windowLimits"]);
    let mut tiers = Vec::new();
    if limits["limited"] == true {
        for (key, period) in [("fiveHour", Period::FiveHour), ("weekly", Period::Week)] {
            let entry = &limits[key];
            if let Some((used, cap)) = number(&entry["used"])
                .zip(number(&entry["cap"]))
                .filter(|(_, cap)| *cap > 0.)
            {
                tiers.push(tier(period, used / cap * 100., &entry["resetAt"]));
            }
        }
    }
    let used = if spent + left > 0. {
        spent / (spent + left) * 100.
    } else {
        0.
    };
    tiers.push(tier(Period::Month, used, &subscription["currentPeriodEnd"]));
    let mut report = Report::new(tiers)?;
    report.plan = text(&subscription["planId"]).or_else(|| text(&root["planId"]));
    Ok(report)
}

// 火山方舟的额度接口用 AK/SK 签名，方舟 API Key 不能调用。

const ARK_HOST: &str = "open.volcengineapi.com";
const ARK_TYPE: &str = "application/json; charset=utf-8";
const ARK_SIGNED: &str = "host;x-date;x-content-sha256;content-type";

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    use hmac::Mac;
    // HMAC 接受任意长度的密钥。
    let mut mac = hmac::Hmac::<Sha256>::new_from_slice(key).expect("HMAC key");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// 空正文 POST 的签名 V4。请求头按火山规定的次序，不按字母排序。返回签名范围与签名。
fn ark_sign(secret: &str, region: &str, query: &str, date: &str) -> (String, String) {
    let empty = hex(&Sha256::digest(b""));
    let request = format!(
        "POST\n/\n{query}\nhost:{ARK_HOST}\nx-date:{date}\nx-content-sha256:{empty}\n\
         content-type:{ARK_TYPE}\n\n{ARK_SIGNED}\n{empty}"
    );
    let day = date.get(..8).unwrap_or(date);
    let scope = format!("{day}/{region}/ark/request");
    let request = hex(&Sha256::digest(request.as_bytes()));
    let message = format!("HMAC-SHA256\n{date}\n{scope}\n{request}");
    let mut key = zeroize::Zeroizing::new(hmac(secret.as_bytes(), day.as_bytes()));
    for part in [region, "ark", "request"] {
        *key = hmac(&key, part.as_bytes());
    }
    let signature = hex(&hmac(&key, message.as_bytes()));
    (scope, signature)
}

fn ark_region(base_url: &str) -> String {
    Url::parse(base_url.trim())
        .ok()
        .and_then(|url| {
            url.host_str()?
                .split('.')
                .find(|p| p.starts_with("cn-") || p.starts_with("ap-"))
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| "cn-beijing".into())
}

fn fetch_volcengine(
    base_url: &str,
    extra: Option<&str>,
    proxy: &MarketProxy,
) -> Result<Report, Failure> {
    let missing = Failure::NeedKey(Plan::Volcengine);
    let (id, secret) = extra.and_then(pair).ok_or(missing)?;
    let region = ark_region(base_url);
    let call = |action: &str| {
        let query = format!("Action={action}&Region={region}&Version=2024-01-01");
        let date = jiff::Timestamp::now()
            .strftime("%Y%m%dT%H%M%SZ")
            .to_string();
        let (scope, signature) = ark_sign(secret, &region, &query, &date);
        let auth = format!(
            "Authorization: HMAC-SHA256 Credential={id}/{scope}, SignedHeaders={ARK_SIGNED}, Signature="
        );
        let extra = format!(
            "X-Date: {date}\r\nX-Content-Sha256: {}\r\nContent-Type: {ARK_TYPE}\r\n",
            hex(&Sha256::digest(b""))
        );
        let url = format!("{}?{query}", Plan::Volcengine.endpoint());
        let body = post_empty(&url, headers(&[&auth, &signature], &extra)?, proxy)?;
        ark_error(&body).map_or(Ok(body), Err)
    };
    let mut last = Failure::NoPlan;
    for (action, parse) in [
        ("GetAFPUsage", agent_plan as fn(&Value) -> Option<Report>),
        ("GetCodingPlanUsage", coding_plan),
    ] {
        match call(action) {
            Ok(body) => {
                if let Some(report) = parse(body.get("Result").unwrap_or(&body)) {
                    return Ok(report);
                }
            }
            // 未订阅其中一种套餐也可能报错，另一种仍要查。
            Err(failure @ (Failure::Http(_) | Failure::Format | Failure::NoPlan)) => last = failure,
            Err(failure) => return Err(failure),
        }
    }
    Err(last)
}

fn ark_error(body: &Value) -> Option<Failure> {
    let error = body["ResponseMetadata"]
        .get("Error")
        .or_else(|| body.get("Error"))?;
    let code = text(&error["Code"]).unwrap_or_default().to_lowercase();
    if code.is_empty() && text(&error["Message"]).is_none() {
        return None;
    }
    let denied = [
        "auth",
        "signature",
        "denied",
        "forbidden",
        "credential",
        "token",
    ]
    .iter()
    .any(|word| code.contains(word));
    Some(if denied {
        Failure::Denied
    } else {
        Failure::NoPlan
    })
}

fn agent_plan(result: &Value) -> Option<Report> {
    let tiers = [
        ("AFPFiveHour", Period::FiveHour),
        ("AFPWeekly", Period::Week),
        ("AFPMonthly", Period::Month),
    ]
    .into_iter()
    .filter_map(|(key, period)| {
        let entry = &result[key];
        let quota = number(&entry["Quota"]).filter(|n| *n > 0.)?;
        let used = number(&entry["Used"]).unwrap_or_default();
        Some(tier(period, used / quota * 100., &entry["ResetTime"]))
    })
    .collect();
    let mut report = Report::new(tiers).ok()?;
    report.plan = text(&result["PlanType"]).map(|p| format!("Agent Plan {p}"));
    Some(report)
}

fn coding_plan(result: &Value) -> Option<Report> {
    let first = |entry: &Value, keys: &[&str]| {
        keys.iter()
            .map(|key| &entry[*key])
            .find(|v| !v.is_null())
            .cloned()
            .unwrap_or_default()
    };
    let tiers = ["QuotaUsage", "Usages", "Details"]
        .iter()
        .find_map(|key| result[*key].as_array())?
        .iter()
        .filter_map(|entry| {
            let label = text(&first(
                entry,
                &["Level", "Type", "Period", "Label", "Window"],
            ))?;
            let period = match label.to_lowercase().as_str() {
                "session" | "5h" | "fivehour" | "five_hour" | "rolling_5h" => Period::FiveHour,
                "weekly" | "week" | "7d" => Period::Week,
                "monthly" | "month" => Period::Month,
                _ => return None,
            };
            let used = number(&first(entry, &["Percent", "UsedPercent", "UsagePercent"]));
            Some(tier(
                period,
                used.unwrap_or_default(),
                &first(entry, &["ResetTime", "ResetTimestamp"]),
            ))
        })
        .collect();
    let mut report = Report::new(tiers).ok()?;
    report.plan = Some("Coding Plan".into());
    Some(report)
}

pub(super) fn kimi(body: &Value) -> Vec<Tier> {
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
        ("monthly", Period::Month),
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

    fn brief(tiers: &[Tier]) -> Vec<(Period, i64, Option<i64>)> {
        tiers
            .iter()
            .map(|t| (t.period.clone(), t.used.round() as i64, t.resets))
            .collect()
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
            ("https://zenmux.ai/api/anthropic", Some(Plan::ZenMux)),
            (
                "https://api.commandcode.ai/provider/v1",
                Some(Plan::CommandCode),
            ),
            ("https://api.commandcode.ai/providers", None),
            (
                "https://ark.cn-beijing.volces.com/api/coding/v3",
                Some(Plan::Volcengine),
            ),
            ("https://ark.cn-beijing.volces.com/api/v3", None),
            ("https://ollama.com", Some(Plan::OllamaCloud)),
            (
                "https://token-plan-cn.xiaomimimo.com/anthropic",
                Some(Plan::MimoTokens),
            ),
            ("https://api.xiaomimimo.com/v1", Some(Plan::Mimo)),
            ("https://api.deepseek.com/anthropic", Some(Plan::DeepSeek)),
            ("https://api.stepfun.ai/v1", Some(Plan::StepFun)),
            ("https://api.siliconflow.cn/v1", Some(Plan::SiliconFlowCn)),
            (
                "https://api.siliconflow.com/v1",
                Some(Plan::SiliconFlowGlobal),
            ),
            ("https://openrouter.ai/api", Some(Plan::OpenRouter)),
            ("https://api.novita.ai/anthropic", Some(Plan::Novita)),
            ("https://evilbigmodel.cn/", None),
            ("https://bigmodel.cn.example.com/", None),
            ("http://127.0.0.1:5000", None),
        ] {
            assert_eq!(Plan::detect(url), plan, "{url}");
            // Command Code 按路径拼出四个接口，另行检查。
            if let Some(plan) = plan.filter(|p| *p != Plan::CommandCode) {
                assert!(crate::online::quota_endpoint(plan.endpoint()), "{url}");
            }
        }
        assert!(headers(&["Authorization: ", "a\r\nX: 1"], "").is_err());
    }

    #[test]
    fn endpoints_accept_only_listed_addresses_and_encoded_queries() {
        let ok = crate::online::quota_endpoint;
        for path in [
            "whoami",
            "billing/credits",
            "billing/subscriptions",
            "usage/summary",
        ] {
            let query = encode("2026-12-01T00:00:00.000Z&x=/\r\n");
            let url = format!("{}/{path}?since={query}", Plan::CommandCode.endpoint());
            assert!(ok(&url), "{url}");
        }
        assert!(!ok("https://api.commandcode.ai/alpha/other"));
        assert!(!ok("https://api.deepseek.com/user/balance?a=b/c"));
        assert!(!ok("http://api.deepseek.com/user/balance"));
        assert!(!ok("https://api.deepseek.com.example.com/user/balance"));
        assert!(!ok("https://open.volcengineapi.com/#x"));
    }

    #[test]
    fn balances_follow_each_provider_unit_and_currency() {
        let read = |plan: Plan, body: Value| plan.parse(&body).map(|r| r.balances);
        for (plan, body, expected) in [
            (
                Plan::DeepSeek,
                json!({"balance_infos": [{"currency": "CNY", "total_balance": "12.50"},
                    {"currency": "USD", "total_balance": "0.00"}]}),
                ("CNY", 12.5),
            ),
            (
                Plan::Mimo,
                json!({"balance_infos": [{"currency": "USD", "total_available": "5",
                    "frozen_balance": "1.5"}]}),
                ("USD", 3.5),
            ),
            (Plan::StepFun, json!({"balance": 7}), ("CNY", 7.)),
            (
                Plan::SiliconFlowGlobal,
                json!({"data": {"totalBalance": "1.25"}}),
                ("USD", 1.25),
            ),
            (
                Plan::OpenRouter,
                json!({"data": {"total_credits": 10, "total_usage": 2.5}}),
                ("USD", 7.5),
            ),
            (
                Plan::Novita,
                json!({"availableBalance": 25000}),
                ("USD", 2.5),
            ),
        ] {
            assert_eq!(
                read(plan, body),
                Ok(vec![(expected.0.into(), expected.1)]),
                "{plan:?}"
            );
            assert_eq!(read(plan, json!({"error": "x"})), Err(Failure::Format));
        }
        // 全部用完时仍显示 0，不能当成没有数据。
        let empty = json!({"balance_infos": [{"currency": "CNY", "total_balance": "0"}]});
        let report = Plan::DeepSeek.parse(&empty).unwrap();
        assert_eq!(report.balances, [("CNY".into(), 0.)]);
        assert!(report.main().is_empty());
    }

    #[test]
    fn zhipu_without_a_plan_falls_back_to_the_account_balance() {
        for message in ["当前用户不存在 Coding Plan", "Coding_Plan not found"] {
            assert!(zhipu_without_plan(
                &json!({"success": false, "msg": message})
            ));
        }
        assert!(!zhipu_without_plan(
            &json!({"success": false, "msg": "token expired"})
        ));
        assert!(!zhipu_without_plan(
            &json!({"success": true, "msg": "no coding plan"})
        ));
        let body = json!({"success": true, "data": {"availableBalance": "8.8", "balance": 9}});
        let read = |plan: Plan| plan.zhipu_balance(&body).unwrap().balances;
        assert_eq!(read(Plan::ZhipuCn), [("CNY".into(), 8.8)]);
        assert_eq!(read(Plan::ZhipuGlobal), [("USD".into(), 8.8)]);
    }

    #[test]
    fn newer_plans_map_their_own_windows() {
        let report = zenmux(&json!({"success": true, "data": {"plan": {"tier": "ultra"},
            "quota_5_hour": {"usage_percentage": 0.0715, "resets_at": "2026-12-27T10:00:00Z"},
            "quota_7_day": {"resets_at": null}}}))
        .unwrap();
        assert_eq!(report.plan.as_deref(), Some("Ultra"));
        assert_eq!(
            brief(&report.tiers),
            [
                (Period::FiveHour, 7, Some(1_798_365_600)),
                (Period::Week, 0, None)
            ]
        );
        assert_eq!(
            brief(&ollama(
                &json!({"included": {"balance_usd": 15, "allowance_usd": 20,
                "period": {"until": 1798365600}}})
            )),
            [(Period::Month, 25, Some(1_798_365_600))]
        );
        assert_eq!(
            brief(&ollama(
                &json!({"included": {"session": {"remaining_percent": 90},
                "weekly": {"remaining_percent": 40}}})
            )),
            [(Period::FiveHour, 10, None), (Period::Week, 60, None)]
        );
        assert_eq!(
            brief(&mimo_plan(
                &json!({"quota": {"total_credits": 200, "remaining_credits": 150},
                "period": {"end_at": "2026-12-27T10:00:00"}})
            )),
            [(Period::Credits, 25, Some(1_798_365_600))]
        );
        let report = command_code(
            &json!({"credits": {"monthlyCredits": 6, "purchasedCredits": -1},
                "windowLimits": {"limited": true, "fiveHour": {"used": 1, "cap": 4},
                    "weekly": {"used": 1, "cap": 0}}}),
            &json!({"data": {"planId": "pro", "currentPeriodEnd": "2026-12-27T10:00:00Z"}}),
            &json!({"totalCost": 2}),
        )
        .unwrap();
        assert_eq!(
            brief(&report.tiers),
            [
                (Period::FiveHour, 25, None),
                (Period::Month, 25, Some(1_798_365_600))
            ]
        );
        assert_eq!(report.plan.as_deref(), Some("pro"));
    }

    #[test]
    fn volcengine_signs_requests_and_reads_both_plans() {
        // 期望值由另一份独立实现算出。
        let query = "Action=GetAFPUsage&Region=cn-beijing&Version=2024-01-01";
        let (scope, signature) = ark_sign("secret", "cn-beijing", query, "20261227T080000Z");
        assert_eq!(scope, "20261227/cn-beijing/ark/request");
        assert_eq!(
            signature,
            "a992254873271398cf70fa9fc0715c4236fce1f7fa58a7b117e58d618672b055"
        );
        assert_eq!(
            ark_region("https://ark.ap-southeast.volces.com/api/coding"),
            "ap-southeast"
        );
        assert_eq!(ark_region("https://ark.volces.com/"), "cn-beijing");
        let error = |code: &str| ark_error(&json!({"ResponseMetadata": {"Error": {"Code": code}}}));
        assert_eq!(error("SignatureDoesNotMatch"), Some(Failure::Denied));
        assert_eq!(error("SubscriptionNotFound"), Some(Failure::NoPlan));
        assert_eq!(ark_error(&json!({"Result": {}})), None);
        let agent = agent_plan(&json!({"PlanType": "Pro",
            "AFPFiveHour": {"Quota": 200, "Used": 50, "ResetTime": 1798365600000i64},
            "AFPWeekly": {"Quota": 0}}))
        .unwrap();
        assert_eq!(
            brief(&agent.tiers),
            [(Period::FiveHour, 25, Some(1_798_365_600))]
        );
        assert!(agent_plan(&json!({})).is_none());
        let coding = coding_plan(&json!({"QuotaUsage": [
            {"Level": "session", "Percent": 12, "ResetTimestamp": 1798365600},
            {"Level": "monthly", "Percent": 40}, {"Level": "other", "Percent": 1}]}))
        .unwrap();
        assert_eq!(
            brief(&coding.tiers),
            [
                (Period::FiveHour, 12, Some(1_798_365_600)),
                (Period::Month, 40, None)
            ]
        );
        // 没有 AK/SK 时直接说明，不发出请求。
        assert_eq!(pair("id:secret"), Some(("id", "secret")));
        assert!(pair("id").is_none() && pair("id:a\r\nb").is_none());
    }
}
