//! 其他 CLI 官方账号的额度，以及 Claude、Codex 自带配置里的第三方地址。
//! 接口与字段含义移植自 cc-switch（MIT，Copyright (c) 2025 Jason Young）；
//! 其中 Grok 账单解析源自 CodexBar（MIT，Copyright (c) 2026 Peter Steinberger）。
use super::{
    Failure, Login, Outcome, Period, Report, fetch, fingerprint, get, headers, number, plans,
    printable, read_file, request_headers, text, tier, timestamp, title,
};
use crate::{connections::MarketProxy, model::Tool};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use url::Url;
use zeroize::Zeroizing;

type Access = Result<(Login, Result<(), Failure>), Failure>;

pub(super) fn query(tool: Tool, proxy: &MarketProxy) -> Outcome {
    let Some(dir) = folder(tool) else {
        return Outcome {
            account: None,
            result: Err(Failure::SignedOut),
        };
    };
    let now = jiff::Timestamp::now().as_second();
    let mut global = false;
    let access = match tool {
        Tool::Gemini => {
            read_file(&dir.join("oauth_creds.json")).and_then(|data| gemini_login(&data, now))
        }
        Tool::Grok => read_file(&dir.join("auth.json")).and_then(|data| grok_login(&data, now)),
        Tool::Kimi => read_file(&dir.join("config.toml")).and_then(|data| {
            let (name, region) = kimi_account(&data)?;
            global = region;
            let file = dir.join("credentials").join(format!("{name}.json"));
            kimi_login(&read_file(&file)?, now)
        }),
        Tool::DeepSeek => read_file(&dir.join(".credentials.yaml"))
            .and_then(|data| dsh_login(&data))
            .map(|login| (login, Ok(()))),
        _ => Err(Failure::SignedOut),
    };
    let (login, usable) = match access {
        Ok(access) => access,
        Err(failure) => {
            return Outcome {
                account: None,
                result: Err(failure),
            };
        }
    };
    let token = login.token.as_str();
    let result = usable.and_then(|()| match tool {
        Tool::Gemini => gemini(token, proxy),
        Tool::Grok => grok(token, proxy, now),
        Tool::Kimi => kimi(token, global, proxy),
        _ => dsh(token, proxy),
    });
    Outcome {
        account: Some(fingerprint(token)),
        result,
    }
}

fn folder(tool: Tool) -> Option<PathBuf> {
    let (var, name) = match tool {
        Tool::Kimi => ("KIMI_CODE_HOME", ".kimi-code"),
        Tool::Grok => ("GROK_HOME", ".grok"),
        Tool::DeepSeek => ("DSH_HOME", ".dsh"),
        Tool::Gemini => ("", ".gemini"),
        _ => return None,
    };
    (!var.is_empty())
        .then(|| std::env::var_os(var))
        .flatten()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(name)))
        .filter(|dir| dir.is_absolute())
}

/// CLI 自带配置里的第三方 API。`key` 可能缺失。
pub(super) struct Native {
    pub base_url: String,
    pub key: Option<Zeroizing<String>>,
}

pub(super) fn native(tool: Tool, dir: &Path) -> Option<Native> {
    let env = |name: &str| std::env::var(name).ok();
    let found = if tool == Tool::Claude {
        let settings = read_file(&dir.join("settings.json"))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        claude_native(&settings, env)
    } else {
        let config = read_file(&dir.join("config.toml")).ok()?;
        let auth = read_file(&dir.join("auth.json"))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        codex_native(std::str::from_utf8(&config).ok()?, &auth, env)
    }?;
    // 显式写官方地址时仍按官方账号查询。
    let official = Url::parse(found.base_url.trim()).ok().is_some_and(|url| {
        matches!(
            url.host_str(),
            Some("api.anthropic.com" | "api.openai.com" | "chatgpt.com")
        )
    });
    (!official).then_some(found)
}

fn claude_native(settings: &Value, env: impl Fn(&str) -> Option<String>) -> Option<Native> {
    // 与 Claude Code 一致，settings.json 的 env 覆盖进程环境变量。
    let read = |name: &str| {
        text(&settings["env"][name]).or_else(|| {
            env(name)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        })
    };
    Some(Native {
        base_url: read("ANTHROPIC_BASE_URL")?,
        key: read("ANTHROPIC_AUTH_TOKEN")
            .or_else(|| read("ANTHROPIC_API_KEY"))
            .map(Zeroizing::new),
    })
}

fn codex_native(
    config: &str,
    auth: &Value,
    env: impl Fn(&str) -> Option<String>,
) -> Option<Native> {
    let config = toml::from_str::<toml::Table>(config).ok()?;
    let name = config.get("model_provider")?.as_str()?;
    let provider = config.get("model_providers")?.get(name)?;
    let field = |key: &str| provider.get(key)?.as_str().map(ToOwned::to_owned);
    Some(Native {
        base_url: field("base_url")?,
        key: field("env_key")
            .and_then(|name| env(&name))
            .or_else(|| field("experimental_bearer_token"))
            .or_else(|| text(&auth["OPENAI_API_KEY"]))
            .filter(|key| !key.is_empty())
            .map(Zeroizing::new),
    })
}

fn login(token: String) -> Login {
    Login {
        token: Zeroizing::new(token),
        account: None,
        plan: None,
    }
}

/// 令牌已过期时，有刷新令牌的 CLI 会在下次运行时自行更新。
fn state(expires: Option<i64>, refresh: &Value, now: i64) -> Result<(), Failure> {
    match expires {
        Some(at) if at <= now && text(refresh).is_some() => Err(Failure::Pending),
        Some(at) if at <= now => Err(Failure::Expired),
        _ => Ok(()),
    }
}

fn token_login(data: &[u8], expires: &str, now: i64) -> Access {
    let root: Value = serde_json::from_slice(data).map_err(|_| Failure::SignedOut)?;
    let token = text(&root["access_token"]).ok_or(Failure::SignedOut)?;
    let usable = state(timestamp(&root[expires]), &root["refresh_token"], now);
    Ok((login(token), usable))
}

fn gemini_login(data: &[u8], now: i64) -> Access {
    token_login(data, "expiry_date", now)
}

fn kimi_login(data: &[u8], now: i64) -> Access {
    token_login(data, "expires_at", now)
}

fn gemini(token: &str, proxy: &MarketProxy) -> Result<Report, Failure> {
    let ask = |action: &str, body: Value| -> Result<Value, Failure> {
        let headers = headers(
            &["Authorization: Bearer ", token],
            "Content-Type: application/json\r\n",
        )?;
        let url = format!("https://cloudcode-pa.googleapis.com/v1internal:{action}");
        let reply = fetch(&url, headers, Some(body.to_string().as_bytes()), proxy)?;
        serde_json::from_slice(&reply).map_err(|_| Failure::Format)
    };
    let account = ask(
        "loadCodeAssist",
        json!({"metadata": {"ideType": "GEMINI_CLI", "pluginType": "GEMINI"}}),
    )?;
    let project = &account["cloudaicompanionProject"];
    let project = text(project)
        .or_else(|| text(&project["id"]))
        .or_else(|| text(&project["projectId"]));
    let body = project.map_or_else(|| json!({}), |id| json!({"project": id}));
    let mut report = gemini_quota(&ask("retrieveUserQuota", body)?)?;
    report.plan = gemini_plan(&account);
    Ok(report)
}

/// 同一档位有多个模型时，取剩余最少的一个。
fn gemini_quota(body: &Value) -> Result<Report, Failure> {
    let mut groups: [Option<(f64, Value)>; 3] = Default::default();
    for bucket in body["buckets"].as_array().into_iter().flatten() {
        let model = bucket["modelId"].as_str().unwrap_or_default();
        let index = if model.contains("flash-lite") {
            2
        } else if model.contains("flash") {
            1
        } else if model.contains("pro") {
            0
        } else {
            continue;
        };
        let left = number(&bucket["remainingFraction"])
            .unwrap_or(1.)
            .clamp(0., 1.);
        let group = &mut groups[index];
        if group.as_ref().is_none_or(|(least, _)| left < *least) {
            *group = Some((left, bucket["resetTime"].clone()));
        }
    }
    Report::new(
        ["Pro", "Flash", "Flash Lite"]
            .into_iter()
            .zip(groups)
            .filter_map(|(name, group)| {
                let (left, reset) = group?;
                Some(tier(Period::Model(name), (1. - left) * 100., &reset))
            })
            .collect(),
    )
}

fn gemini_plan(account: &Value) -> Option<String> {
    let name = |tier: &Value| {
        text(&tier["name"]).map(|n| n.strip_prefix("Google ").unwrap_or(&n).to_owned())
    };
    name(&account["paidTier"]).or_else(|| {
        let current = &account["currentTier"];
        match current["id"].as_str() {
            Some("free-tier") => Some("Free".into()),
            Some("standard-tier") => Some("Paid".into()),
            _ => name(current),
        }
    })
}

/// 返回凭据文件名和是否国际站。
fn kimi_account(config: &[u8]) -> Result<(String, bool), Failure> {
    let config = std::str::from_utf8(config)
        .ok()
        .and_then(|s| toml::from_str::<toml::Table>(s).ok())
        .ok_or(Failure::SignedOut)?;
    let field = |v: &toml::Value, key: &str| {
        v.get(key)?
            .as_str()
            .map(ToOwned::to_owned)
            .filter(|s| !s.is_empty())
    };
    let (provider, oauth, key) = config
        .get("providers")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(|t| t.values())
        .find_map(|p| {
            let oauth = p.get("oauth")?;
            (field(p, "type")? == "kimi").then_some((p, oauth, field(oauth, "key")?))
        })
        .ok_or(Failure::SignedOut)?;
    let name = key.strip_prefix("oauth/").unwrap_or(&key);
    // 名称来自配置文件，不能借它读取其他目录。系统钥匙串里的登录不读取。
    let safe = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && !name.is_empty()
        && !name.starts_with('.');
    if !safe || field(oauth, "storage").is_some_and(|s| s != "file") {
        return Err(Failure::SignedOut);
    }
    let global = field(oauth, "oauth_host")
        .is_some_and(|host| host.trim_end_matches('/') == "https://auth.kimi.ai")
        || field(provider, "base_url").is_some_and(|u| u.starts_with("https://api.kimi.ai/"));
    Ok((name.to_owned(), global))
}

fn kimi(token: &str, global: bool, proxy: &MarketProxy) -> Result<Report, Failure> {
    let ask = |path: &str| {
        let host = if global {
            "api.kimi.ai"
        } else {
            "api.kimi.com"
        };
        get(
            &format!("https://{host}/coding/v1/{path}"),
            headers(&["Authorization: Bearer ", token], "")?,
            proxy,
        )
    };
    let mut report = Report::new(plans::kimi(&ask("usages")?))?;
    // 套餐名查不到不影响额度。
    report.plan = ask("me").ok().and_then(|me| text(&me["user_level_name"]));
    Ok(report)
}

fn grok_login(data: &[u8], now: i64) -> Access {
    let root: Value = serde_json::from_slice(data).map_err(|_| Failure::SignedOut)?;
    let scopes = root.as_object().ok_or(Failure::SignedOut)?;
    let find = |wanted: fn(&str) -> bool| {
        scopes
            .iter()
            .filter(|(scope, _)| wanted(scope))
            .find_map(|(_, entry)| Some((entry, text(&entry["key"])?)))
    };
    let (entry, token) = find(|s| s.starts_with("https://auth.x.ai::"))
        .or_else(|| find(|s| s.contains("/sign-in")))
        .ok_or(Failure::SignedOut)?;
    let expires = &entry["expires_at"];
    // 旧记录的时间不带时区，为 UTC。
    let expires = timestamp(expires).or_else(|| {
        let time = expires.as_str()?.parse::<jiff::civil::DateTime>().ok()?;
        let time = time.to_zoned(jiff::tz::TimeZone::UTC).ok()?;
        Some(time.timestamp().as_second())
    });
    Ok((login(token), state(expires, &entry["refresh_token"], now)))
}

fn grok(token: &str, proxy: &MarketProxy, now: i64) -> Result<Report, Failure> {
    let auth = ["Authorization: Bearer ", token];
    let billing = request_headers(
        &auth,
        "*/*",
        "Origin: https://grok.com\r\nReferer: https://grok.com/?_s=usage\r\n\
         Content-Type: application/grpc-web+proto\r\nx-grpc-web: 1\r\n\
         x-user-agent: connect-es/2.1.1\r\n",
    )?;
    // 空的 gRPC-web 帧。
    let reply = fetch(
        "https://grok.com/grok_api_v2.GrokBuildBilling/GetGrokCreditsConfig",
        billing,
        Some(&[0; 5]),
        proxy,
    )?;
    let mut report = grok_billing(&reply, now)?;
    report.plan = headers(&auth, "")
        .and_then(|h| get("https://cli-chat-proxy.grok.com/v1/settings", h, proxy))
        .ok()
        .and_then(|body| grok_plan(&body));
    Ok(report)
}

fn grok_plan(body: &Value) -> Option<String> {
    let field = |key: &str| text(&body["settings"][key]).or_else(|| text(&body[key]));
    field("subscription_tier_display").or_else(|| {
        let raw = field("subscription_tier")?.to_ascii_lowercase();
        let letters = raw.replace(|c: char| !c.is_ascii_alphabetic(), "");
        Some(match letters.as_str() {
            "supergrokheavy" | "heavy" => "SuperGrok Heavy".into(),
            "supergrok" => "SuperGrok".into(),
            _ => title(&raw),
        })
    })
}

/// 拆出 gRPC-web 帧。长度越界时整段作废。
fn frames(data: &[u8]) -> Option<Vec<(u8, &[u8])>> {
    let (mut all, mut rest) = (Vec::new(), data);
    while !rest.is_empty() {
        let head = rest.first_chunk::<5>()?;
        let size = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        let body = rest[5..].get(..size)?;
        all.push((head[0], body));
        rest = &rest[5 + size..];
    }
    Some(all)
}

fn grpc_failure(trailer: &[u8]) -> Option<Failure> {
    let (mut status, mut message) = (0, String::new());
    for line in String::from_utf8_lossy(trailer).lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "grpc-status" => status = value.parse().unwrap_or(0),
            "grpc-message" => {
                message = percent_encoding::percent_decode_str(value)
                    .decode_utf8_lossy()
                    .to_lowercase();
            }
            _ => {}
        }
    }
    let rejected = ["auth", "token", "credential"]
        .iter()
        .any(|word| message.contains(word));
    match status {
        0 => None,
        16 => Some(Failure::Denied),
        7 if rejected => Some(Failure::Denied),
        9 if message.contains("no personal team") => Some(Failure::NoPlan),
        4 | 14 => Some(Failure::Network),
        _ => Some(Failure::Format),
    }
}

/// 没有公开的消息定义，按字段路径和数值范围辨认用量与重置时间。
#[derive(Default)]
struct Fields {
    floats: Vec<(Vec<u64>, f32)>,
    numbers: Vec<(Vec<u64>, u64)>,
}

fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

impl Fields {
    fn scan(&mut self, bytes: &[u8], path: &[u64]) {
        let mut at = 0;
        while at < bytes.len() {
            let start = at;
            let Some(key) = varint(bytes, &mut at).filter(|k| *k != 0) else {
                at = start + 1;
                continue;
            };
            let mut path = path.to_vec();
            path.push(key >> 3);
            match key & 7 {
                0 => match varint(bytes, &mut at) {
                    Some(value) => self.numbers.push((path, value)),
                    None => at = start + 1,
                },
                1 => at += 8,
                2 => {
                    let body = varint(bytes, &mut at)
                        .and_then(|n| usize::try_from(n).ok())
                        .and_then(|n| bytes[at..].get(..n));
                    let Some(body) = body else {
                        at = start + 1;
                        continue;
                    };
                    if path.len() <= 4 {
                        self.scan(body, &path);
                    }
                    at += body.len();
                }
                5 => {
                    let Some(raw) = bytes[at..].first_chunk::<4>() else {
                        return;
                    };
                    self.floats.push((path, f32::from_le_bytes(*raw)));
                    at += 4;
                }
                _ => at = start + 1,
            }
        }
    }
}

fn grok_billing(data: &[u8], now: i64) -> Result<Report, Failure> {
    let mut fields = Fields::default();
    match frames(data).filter(|all| !all.is_empty()) {
        Some(all) => {
            for (flags, body) in all {
                if flags & 0x80 == 0 {
                    fields.scan(body, &[]);
                } else if let Some(failure) = grpc_failure(body) {
                    return Err(failure);
                }
            }
        }
        // 也可能直接返回没有分帧的消息。
        None => fields.scan(data, &[]),
    }
    let used = fields
        .floats
        .iter()
        .filter(|(path, n)| path.last() == Some(&1) && (0. ..=100.).contains(n))
        .min_by_key(|(path, _)| path.len())
        .map(|(_, n)| f64::from(*n));
    let later = |wanted: Option<&[u64]>| {
        fields
            .numbers
            .iter()
            .filter(|(path, _)| wanted.is_none_or(|w| path == w))
            .filter(|(_, n)| (1_700_000_000..=2_100_000_000).contains(n))
            .map(|(_, n)| *n as i64)
            .filter(|n| *n > now)
            .min()
    };
    let reset = later(Some(&[1, 5, 1])).or_else(|| later(None));
    // 用量为 0 时字段会被省略，要有周期标记才能当作 0%。
    let unused = fields.floats.is_empty()
        && reset.is_some()
        && fields
            .numbers
            .iter()
            .any(|(path, n)| path.starts_with(&[1, 6]) || path == &[1, 8, 1] && matches!(n, 1 | 2));
    let used = used.or(unused.then_some(0.)).ok_or(Failure::Format)?;
    let days = reset.map(|at| ((at - now) as f64 / 86_400.).round() as i64);
    let period = match days {
        Some(4..=12) => Period::Week,
        Some(20..=45) => Period::Month,
        _ => Period::Credits,
    };
    Report::new(vec![tier(period, used, &json!(reset))])
}

const DSH_RECORD: [&str; 2] = ["records", "deepseek-account-platform/default"];
const DSH_ORIGIN: &str = "https://platform.deepseek.com";

fn dsh_login(data: &[u8]) -> Result<Login, Failure> {
    let source = std::str::from_utf8(data).map_err(|_| Failure::SignedOut)?;
    // JSON 也是合法的 YAML。
    let json = serde_json::from_str::<Value>(source).ok();
    let read = |path: &[&str]| {
        let path = DSH_RECORD.iter().chain(path).copied().collect::<Vec<_>>();
        match &json {
            Some(root) => {
                let value = path.iter().try_fold(root, |v, key| v.get(key))?;
                text(value).or_else(|| Some(value.as_i64()?.to_string()))
            }
            None => yaml(source, &path),
        }
    };
    let issuer = read(&["payload", "issuer"]).ok_or(Failure::SignedOut)?;
    if read(&["kind"]).as_deref() != Some("grant")
        || read(&["payload", "version"]).as_deref() != Some("1")
        || issuer.trim_end_matches('/') != DSH_ORIGIN
    {
        return Err(Failure::SignedOut);
    }
    let token = read(&["payload", "token"])
        .filter(|t| printable(t))
        .ok_or(Failure::SignedOut)?;
    Ok(login(token))
}

/// 只认块状映射中的单行或折行标量，足够读取 dsh 写出的凭据；其他写法当作没有登录。
fn yaml(source: &str, wanted: &[&str]) -> Option<String> {
    let indent = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let mut lines = source
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .peekable();
    let mut path: Vec<(usize, String)> = Vec::new();
    while let Some(line) = lines.next() {
        let depth = indent(line);
        path.retain(|(level, _)| *level < depth);
        let line = line.trim();
        let (key, value) = match line.strip_prefix(['"', '\'']) {
            Some(rest) => {
                let end = rest.find(line.chars().next()?)?;
                (
                    &rest[..end],
                    rest[end + 1..].trim_start().strip_prefix(':')?,
                )
            }
            None => match line.split_once(": ") {
                Some(pair) => pair,
                None => match line.strip_suffix(':') {
                    Some(key) => (key, ""),
                    None => continue,
                },
            },
        };
        path.push((depth, key.trim().to_owned()));
        if !path
            .iter()
            .map(|(_, k)| k.as_str())
            .eq(wanted.iter().copied())
        {
            continue;
        }
        let value = value.trim();
        if matches!(value, "" | ">" | ">-" | "|" | "|-") {
            let mut joined = String::new();
            while let Some(next) = lines.next_if(|l| indent(l) > depth) {
                joined.push_str(next.trim());
            }
            return Some(joined).filter(|s| !s.is_empty());
        }
        let quoted = value
            .strip_prefix('"')
            .map(|rest| (rest, '"'))
            .or_else(|| value.strip_prefix('\'').map(|rest| (rest, '\'')));
        let value = match quoted {
            // 带转义的值不猜。
            Some((rest, mark)) => rest.split_once(mark).filter(|(v, _)| !v.contains('\\'))?.0,
            None => value.split(" #").next().unwrap_or(value).trim_end(),
        };
        return Some(value.to_owned()).filter(|s| !s.is_empty());
    }
    None
}

fn dsh(token: &str, proxy: &MarketProxy) -> Result<Report, Failure> {
    let offset = jiff::Zoned::now().offset().seconds();
    let headers = headers(
        &["x-dsh-auth-token: ", token],
        &format!(
            "x-client-platform: web\r\nx-client-bundle-id:\r\nx-client-locale: zh_CN\r\n\
             x-client-timezone-offset: {offset}\r\n"
        ),
    )?;
    dsh_wallets(&get(
        &format!("{DSH_ORIGIN}/api/v0/users/get_user_summary"),
        headers,
        proxy,
    )?)
}

fn dsh_wallets(body: &Value) -> Result<Report, Failure> {
    match body["code"].as_i64() {
        Some(0) => {}
        Some(40003) => return Err(Failure::Denied),
        _ => return Err(Failure::Format),
    }
    let data = &body["data"]["biz_data"];
    let read = |key: &str| {
        data[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| Some((text(&v["currency"])?, number(&v["balance"])?)))
            .collect::<Vec<_>>()
    };
    let mut report = Report::balance(read("normal_wallets"))?;
    report.bonus = read("bonus_wallets");
    report.bonus.retain(|(_, n)| *n > 0.);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_798_000_000;

    fn message(field: u8, body: &[u8]) -> Vec<u8> {
        [&[field << 3 | 2, body.len() as u8], body].concat()
    }

    fn number_field(field: u8, mut value: u64) -> Vec<u8> {
        let mut out = vec![field << 3];
        while value >= 0x80 {
            out.push(value as u8 | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
        out
    }

    fn float_field(field: u8, value: f32) -> Vec<u8> {
        [&[field << 3 | 5], &value.to_le_bytes()[..]].concat()
    }

    fn frame(flags: u8, body: &[u8]) -> Vec<u8> {
        [&[flags], &(body.len() as u32).to_be_bytes()[..], body].concat()
    }

    #[test]
    fn grok_finds_usage_and_period_in_untyped_messages() {
        let reset = NOW + 30 * 86_400;
        let period = message(5, &number_field(1, reset as u64));
        let deep = message(2, &float_field(1, 99.));
        let body = message(1, &[deep, float_field(1, 37.5), period.clone()].concat());
        let mut data = frame(0, &body);
        data.extend(frame(0x80, b"grpc-status: 0\r\n"));
        let report = grok_billing(&data, NOW).unwrap();
        let first = &report.tiers[0];
        assert_eq!((first.used, first.resets), (37.5, Some(reset)));
        assert_eq!(first.period, Period::Month);
        // 没有分帧，也没有重置时间。
        let bare = grok_billing(&message(1, &float_field(1, 12.)), NOW).unwrap();
        assert_eq!(bare.tiers[0].period, Period::Credits);
        // 0% 会被省略，只有周期标记能证明尚未使用。
        let unused = message(
            1,
            &[period.clone(), message(6, &number_field(1, 3))].concat(),
        );
        assert_eq!(
            grok_billing(&frame(0, &unused), NOW).unwrap().tiers[0].used,
            0.
        );
        assert_eq!(
            grok_billing(&frame(0, &message(1, &period)), NOW),
            Err(Failure::Format)
        );
        for (trailer, failure) in [
            ("grpc-status: 16", Failure::Denied),
            (
                "grpc-status: 7\r\ngrpc-message: bad%20token",
                Failure::Denied,
            ),
            (
                "grpc-status: 9\r\ngrpc-message: no%20personal%20team",
                Failure::NoPlan,
            ),
            ("grpc-status: 14", Failure::Network),
        ] {
            assert_eq!(
                grok_billing(&frame(0x80, trailer.as_bytes()), NOW),
                Err(failure)
            );
        }
        // 截断或随机内容不能越界。
        for end in 0..data.len() {
            let _ = grok_billing(&data[..end], NOW);
        }
        assert_eq!(grok_billing(&[], NOW), Err(Failure::Format));
    }

    #[test]
    fn grok_login_prefers_the_current_scope_and_reads_utc_expiry() {
        let read = |v: Value| {
            grok_login(v.to_string().as_bytes(), NOW)
                .map(|(login, usable)| (login.token.to_string(), usable))
        };
        assert_eq!(
            read(json!({
                "https://accounts.x.ai/sign-in": {"key": "old"},
                "https://auth.x.ai::id": {"key": "new", "expires_at": "2020-01-01T00:00:00",
                    "refresh_token": "r"}
            })),
            Ok(("new".into(), Err(Failure::Pending)))
        );
        assert_eq!(
            read(json!({
                "https://accounts.x.ai/sign-in": {"key": "old"},
                "https://auth.x.ai::id": {"key": ""}
            })),
            Ok(("old".into(), Ok(())))
        );
        assert_eq!(
            read(json!({"other": {"key": "x"}})),
            Err(Failure::SignedOut)
        );
        assert_eq!(
            grok_plan(&json!({"settings": {"subscription_tier": "SUPERGROK_HEAVY"}})).as_deref(),
            Some("SuperGrok Heavy")
        );
    }

    #[test]
    fn gemini_reports_the_tightest_model_of_each_family() {
        let report = gemini_quota(&json!({"buckets": [
            {"modelId": "gemini-2.5-flash-lite", "remainingFraction": 1},
            {"modelId": "gemini-2.5-pro", "remainingFraction": 0.9},
            {"modelId": "gemini-3-pro", "remainingFraction": 0.25, "resetTime": "2026-12-27T10:00:00Z"},
            {"modelId": "gemini-2.5-flash"}
        ]}))
        .unwrap();
        let brief = report
            .tiers
            .iter()
            .map(|t| (t.period.clone(), t.used.round() as i64))
            .collect::<Vec<_>>();
        assert_eq!(
            brief,
            [
                (Period::Model("Pro"), 75),
                (Period::Model("Flash"), 0),
                (Period::Model("Flash Lite"), 0)
            ]
        );
        assert_eq!(report.tiers[0].resets, Some(1_798_365_600));
        assert_eq!(report.main().len(), 2);
        for (account, plan) in [
            (
                json!({"paidTier": {"name": "Google AI Pro"}}),
                Some("AI Pro"),
            ),
            (
                json!({"currentTier": {"id": "free-tier", "name": "x"}}),
                Some("Free"),
            ),
            (json!({}), None),
        ] {
            assert_eq!(gemini_plan(&account).as_deref(), plan);
        }
        let login = |expiry: i64| {
            let data = json!({"access_token": "a", "refresh_token": "r", "expiry_date": expiry});
            gemini_login(data.to_string().as_bytes(), NOW).map(|(_, usable)| usable)
        };
        assert_eq!(login(1), Ok(Err(Failure::Pending)));
        assert_eq!(login((NOW + 60) * 1000), Ok(Ok(())));
    }

    #[test]
    fn kimi_account_selects_region_and_rejects_unsafe_names() {
        let read = |key: &str, extra: &str| {
            kimi_account(
                format!(
                    "[providers.api]\ntype = \"kimi\"\napi_key = \"k\"\n\
                     [providers.\"managed:kimi-code\"]\ntype = \"kimi\"\n\
                     oauth = {{ key = \"{key}\"{extra} }}\n"
                )
                .as_bytes(),
            )
        };
        assert_eq!(read("oauth/kimi-code", ""), Ok(("kimi-code".into(), false)));
        assert_eq!(
            read(
                "oauth/k",
                ", oauth_host = \"https://auth.kimi.ai\", storage = \"file\""
            ),
            Ok(("k".into(), true))
        );
        for (key, extra) in [
            ("oauth/../secret", ""),
            ("..", ""),
            ("k", ", storage = \"keyring\""),
        ] {
            assert_eq!(read(key, extra), Err(Failure::SignedOut), "{key}");
        }
    }

    #[test]
    fn dsh_reads_only_the_platform_grant() {
        let file = |issuer: &str, token: &str| {
            format!(
                "# 说明\nversion: 1\nrecords:\n  other/default:\n    kind: grant\n    payload:\n      \
                 token: wrong\n  \"deepseek-account-platform/default\":\n    kind: grant\n    payload:\n      \
                 version: 1\n      token: {token}\n      issuer: '{issuer}'\n"
            )
        };
        let read = |s: &str| dsh_login(s.as_bytes()).map(|l| l.token.to_string());
        for token in [
            "abc.def",
            "\"abc.def\"",
            ">-\n        abc.def",
            "abc.def # 备注",
        ] {
            assert_eq!(
                read(&file(DSH_ORIGIN, token)),
                Ok("abc.def".into()),
                "{token}"
            );
        }
        assert_eq!(
            read(&file("https://example.com", "abc")),
            Err(Failure::SignedOut)
        );
        assert_eq!(
            read(&file(DSH_ORIGIN, "\"a\\nb\"")),
            Err(Failure::SignedOut)
        );
        let same = json!({"records": {"deepseek-account-platform/default": {"kind": "grant",
            "payload": {"version": 1, "token": "t", "issuer": "https://platform.deepseek.com/"}}}});
        assert_eq!(read(&same.to_string()), Ok("t".into()));

        let report = dsh_wallets(&json!({"code": 0, "data": {"biz_data": {
            "normal_wallets": [{"currency": "CNY", "balance": "12.50"}],
            "bonus_wallets": [{"currency": "CNY", "balance": "0"}, {"currency": "CNY", "balance": "3"}]
        }}}))
        .unwrap();
        assert_eq!(report.balances, [("CNY".into(), 12.5)]);
        assert_eq!(report.bonus, [("CNY".into(), 3.)]);
        assert_eq!(dsh_wallets(&json!({"code": 40003})), Err(Failure::Denied));
    }

    #[test]
    fn native_configs_reveal_third_party_addresses() {
        let settings = json!({"env": {"ANTHROPIC_BASE_URL": "https://api.deepseek.com/anthropic",
            "ANTHROPIC_AUTH_TOKEN": "file"}});
        let env = |name: &str| (name == "ANTHROPIC_AUTH_TOKEN").then(|| "env".to_owned());
        let claude = claude_native(&settings, env).unwrap();
        assert_eq!(claude.base_url, "https://api.deepseek.com/anthropic");
        assert_eq!(claude.key.unwrap().as_str(), "file");
        assert!(claude_native(&json!({}), env).is_none());

        let config =
            "model_provider = \"x\"\n[model_providers.x]\nbase_url = \"https://api.z.ai/v1\"\n";
        let auth = json!({"OPENAI_API_KEY": "auth"});
        let key = |config: &str| {
            let found = codex_native(config, &auth, |name| (name == "K").then(|| "env".into()));
            found.unwrap().key.unwrap().to_string()
        };
        assert_eq!(key(config), "auth");
        assert_eq!(key(&format!("{config}env_key = \"K\"\n")), "env");
        assert_eq!(
            key(&format!("{config}experimental_bearer_token = \"b\"\n")),
            "b"
        );
        assert!(codex_native("model = \"gpt\"", &auth, |_| None).is_none());

        let dir = tempfile::tempdir().unwrap();
        let write = |url: &str| {
            let text = format!("model_provider=\"x\"\n[model_providers.x]\nbase_url=\"{url}\"\n");
            std::fs::write(dir.path().join("config.toml"), text).unwrap();
            native(Tool::Codex, dir.path())
        };
        assert!(write("https://api.openai.com/v1").is_none());
        assert!(write("http://127.0.0.1:5000/v1").is_some_and(|n| n.key.is_none()));
    }
}
