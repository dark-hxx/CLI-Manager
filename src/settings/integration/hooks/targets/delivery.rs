use super::{Config, EVENTS, Engine, Provider, STANDARD, Target};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use url::Url;
use zeroize::Zeroizing;

struct Message {
    title: String,
    body: String,
    event: &'static str,
    source: String,
    project: String,
    time: String,
    id: String,
}
impl Message {
    fn new(source: &str, event: usize, project: &str) -> Self {
        let (key, label, _, icon) = EVENTS[event];
        let action = match (source, event) {
            ("Pi", 3) => "本轮结束",
            (_, 3) => "执行完毕",
            (_, 4) => "执行失败",
            _ => label,
        };
        let project = project.trim();
        let project = if project.is_empty() {
            "Unknown Project"
        } else {
            project
        };
        let icon = if source == "Pi" && event == 3 {
            "⏹"
        } else {
            icon
        };
        let title = format!("CLI-Manager · {icon} {action}");
        let summary = match (source, event) {
            ("Pi", 3) => format!("{source} - {project} 本轮结束"),
            (_, 3) => format!("{source} - {project} 执行完毕"),
            (_, 4) => format!("{source} - {project} 执行失败"),
            _ => format!("{source} - {project} {label}"),
        };
        let time = jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S").to_string();
        Self {
            body: format!("{title}\nCLI: {source}\nProject: {project}\n{time}\n{summary}"),
            title,
            event: key,
            source: source.into(),
            project: project.to_owned(),
            time,
            id: uuid::Uuid::new_v4().to_string(),
        }
    }
    fn render(&self, s: &str) -> String {
        s.replace("{{title}}", &self.title)
            .replace("{{body}}", &self.body)
            .replace("{{source}}", &self.source)
            .replace("{{id}}", &self.id)
            .replace("{{event}}", self.event)
            .replace("{{time}}", &self.time)
            .replace("{{project}}", &self.project)
    }
    fn apply(&self, v: &mut Value) {
        match v {
            Value::Array(xs) => xs.iter_mut().for_each(|x| self.apply(x)),
            Value::Object(obj) => obj.values_mut().for_each(|x| self.apply(x)),
            Value::String(s) => *s = self.render(s),
            _ => {}
        }
    }
    fn pairs(&self, raw: &str) -> Option<Vec<(String, String)>> {
        raw.lines()
            .filter(|s| !s.trim().is_empty())
            .map(|s| {
                let (k, v) = s.split_once('=')?;
                (!k.trim().is_empty()).then(|| (self.render(k.trim()), self.render(v.trim())))
            })
            .collect()
    }
}

struct Request {
    url: Url,
    headers: Zeroizing<String>,
    body: Option<Zeroizing<Vec<u8>>>,
}

fn url(raw: &str) -> Option<Url> {
    if raw.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none())
    .then_some(url)
}
fn sign(key: &str, input: &str) -> Option<String> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).ok()?;
    mac.update(input.as_bytes());
    Some(STANDARD.encode(mac.finalize().into_bytes()))
}
fn form(data: Vec<(String, String)>) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(data)
        .finish()
}
fn header(headers: &mut String, key: &str, value: &str) -> Option<()> {
    if key.is_empty()
        || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || matches!(
            key.to_ascii_lowercase().as_str(),
            "host" | "content-length" | "connection" | "transfer-encoding" | "proxy-authorization"
        )
        || value.chars().any(char::is_control)
        || !value.is_ascii()
    {
        return None;
    }
    headers.push_str(key);
    headers.push_str(": ");
    headers.push_str(value);
    headers.push_str("\r\n");
    Some(())
}

impl Config {
    fn required(&self, key: &str) -> Option<&str> {
        let s = self.get(key);
        (!s.is_empty()).then_some(s)
    }
    fn endpoint(&self, default: &str, path: &str) -> Option<Url> {
        let mut endpoint = url(self.required("serverUrl").unwrap_or(default))?;
        if matches!(path, "." | "..") || path.contains('/') {
            return None;
        }
        endpoint.path_segments_mut().ok()?.pop_if_empty().push(path);
        Some(endpoint)
    }
    fn build(&self, p: Provider, message: &Message) -> Option<Request> {
        let mut headers = Zeroizing::new(String::new());
        let mut mime = "application/json";
        let mut post = true;
        let mut raw = None;
        let mut json = Value::Null;
        let title = &message.title;
        let body = &message.body;
        let mut extras: &[&str] = &[];
        let now = jiff::Timestamp::now();
        let endpoint = match p {
            Provider::DingTalk | Provider::WeCom | Provider::Feishu => {
                let mut endpoint = url(self.get("webhookUrl"))?;
                json = if p == Provider::Feishu {
                    json!({"msg_type":"text","content":{"text":body}})
                } else {
                    json!({"msgtype":"text","text":{"content":body}})
                };
                if let Some(secret) = self.required("secret") {
                    if p == Provider::DingTalk {
                        let stamp = now.as_millisecond().to_string();
                        let sig = sign(secret, &format!("{stamp}\n{secret}"))?;
                        endpoint
                            .query_pairs_mut()
                            .append_pair("timestamp", &stamp)
                            .append_pair("sign", &sig);
                    } else if p == Provider::Feishu {
                        let stamp = now.as_second().to_string();
                        json["sign"] = sign(&format!("{stamp}\n{secret}"), "")?.into();
                        json["timestamp"] = stamp.into();
                    }
                }
                endpoint
            }
            Provider::Bark => {
                json = json!({"title":title,"body":body});
                extras = &["group", "sound", "level"];
                self.endpoint("https://api.day.app", self.required("deviceKey")?)?
            }
            Provider::PushPlus => {
                json = json!({"token":self.required("token")?,"title":title,"content":body});
                extras = &["channel", "template", "topic", "webhook"];
                url("https://www.pushplus.plus/send")?
            }
            Provider::WxPusher => {
                json = json!({"content":body,"contentType":1,"summary":title});
                if let Some(spt) = self.required("spt") {
                    json["spt"] = spt.into();
                } else {
                    json["appToken"] = self.required("appToken")?.into();
                    let uids: Vec<_> = self
                        .get("uids")
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    let topics: Vec<i64> = self
                        .get("topicIds")
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::parse)
                        .collect::<Result<_, _>>()
                        .ok()?;
                    if uids.is_empty() && topics.is_empty() {
                        return None;
                    }
                    json["uids"] = json!(uids);
                    json["topicIds"] = json!(topics);
                }
                url("https://wxpusher.zjiecode.com/api/send/message")?
            }
            Provider::ServerChan => {
                let key = self.required("sendKey")?;
                if !key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                {
                    return None;
                }
                mime = "application/x-www-form-urlencoded";
                raw = Some(form(vec![
                    ("title".to_owned(), title.clone()),
                    ("desp".to_owned(), body.clone()),
                ]));
                if key.starts_with("sctp") {
                    url(&format!("https://{key}.push.ft07.com/send"))?
                } else {
                    url(&format!("https://sctapi.ftqq.com/{key}.send"))?
                }
            }
            Provider::Telegram => {
                json = json!({"chat_id":self.required("chatId")?,"text":body,"disable_web_page_preview":true});
                if let Some(thread) = self.required("messageThreadId") {
                    json["message_thread_id"] = thread.parse::<i64>().ok()?.into();
                }
                let token = self.required("botToken")?;
                if !token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
                {
                    return None;
                }
                url(&format!("https://api.telegram.org/bot{token}/sendMessage"))?
            }
            Provider::Ntfy => {
                mime = "text/plain; charset=utf-8";
                raw = Some(body.clone());
                header(
                    &mut headers,
                    "Title",
                    &format!("=?UTF-8?B?{}?=", STANDARD.encode(title)),
                )?;
                for (k, h) in [("priority", "Priority"), ("tags", "Tags")] {
                    if let Some(v) = self.required(k) {
                        header(&mut headers, h, v)?
                    }
                }
                self.endpoint("https://ntfy.sh", self.required("topic")?)?
            }
            Provider::Gotify => {
                let mut endpoint = self.endpoint("", "message")?;
                endpoint
                    .query_pairs_mut()
                    .append_pair("token", self.required("appToken")?);
                let priority = self
                    .required("priority")
                    .unwrap_or("5")
                    .parse::<i64>()
                    .ok()?;
                json = json!({"title":title,"message":body,"priority":priority});
                endpoint
            }
            Provider::Custom => {
                let mut endpoint = url(&message.render(self.get("url")))?;
                let pairs = message.pairs(self.get("query"))?;
                if !pairs.is_empty() {
                    endpoint.query_pairs_mut().extend_pairs(pairs);
                }
                for (name, value) in message.pairs(self.get("headers"))? {
                    header(&mut headers, &name, &value)?;
                }
                match self.get("method") {
                    "GET" => post = false,
                    "POST" | "" => match self.get("bodyType") {
                        "" | "json" => {
                            json = serde_json::from_str(self.get("jsonBody")).ok()?;
                            message.apply(&mut json);
                        }
                        "form" => {
                            mime = "application/x-www-form-urlencoded";
                            raw = Some(form(message.pairs(self.get("formBody"))?));
                        }
                        "text" => {
                            mime = "text/plain; charset=utf-8";
                            raw = Some(message.render(self.get("textBody")));
                        }
                        _ => return None,
                    },
                    _ => return None,
                }
                endpoint
            }
        };
        for key in extras {
            if let Some(v) = self.required(key) {
                json[*key] = v.into()
            }
        }
        if matches!(p, Provider::Ntfy | Provider::Bark) {
            match self.get("authType") {
                "bearer" => header(
                    &mut headers,
                    "Authorization",
                    &format!("Bearer {}", self.required("authToken")?),
                )?,
                "basic" => {
                    let auth = STANDARD.encode(format!(
                        "{}:{}",
                        self.required("basicUsername")?,
                        self.required("basicPassword")?
                    ));
                    header(&mut headers, "Authorization", &format!("Basic {auth}"))?;
                }
                "" | "none" => {}
                _ => return None,
            }
        }
        let body = if post {
            if !headers
                .lines()
                .any(|l| l.to_ascii_lowercase().starts_with("content-type:"))
            {
                header(&mut headers, "Content-Type", mime)?;
            }
            let data = raw.unwrap_or_else(|| json.to_string());
            if data.len() > 65536 {
                return None;
            }
            Some(Zeroizing::new(data.into_bytes()))
        } else {
            None
        };
        if endpoint.as_str().len() > 8192 || headers.len() > 16384 {
            return None;
        }
        Some(Request {
            url: endpoint,
            headers,
            body,
        })
    }
}

fn accepted(provider: Provider, bytes: &[u8]) -> bool {
    if provider == Provider::Custom {
        return true;
    }
    let Ok(v) = serde_json::from_slice::<Value>(bytes) else {
        return false;
    };
    match provider {
        Provider::DingTalk | Provider::WeCom => v["errcode"] == 0,
        Provider::Feishu | Provider::ServerChan => v["code"] == 0,
        Provider::Bark | Provider::PushPlus => v["code"] == 200,
        Provider::WxPusher => v["code"] == 1000,
        Provider::Telegram => v["ok"] == true,
        Provider::Ntfy | Provider::Gotify => v["id"].is_string() || v["id"].is_i64(),
        Provider::Custom => true,
    }
}

pub(super) fn valid(c: &Config, p: Provider) -> bool {
    c.build(p, &Message::new("CLI-Manager", 3, "CLI-Manager"))
        .is_some()
}

pub(super) fn send(
    t: &Target,
    source: &str,
    event: usize,
    project: &str,
    current: &dyn Fn() -> bool,
) -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let Some(r) = t
            .open()
            .and_then(|cfg| cfg.build(t.provider, &Message::new(source, event, project)))
        else {
            return false;
        };
        crate::online::private(
            &r.url,
            r.headers,
            65536,
            r.body.as_ref().map(|b| b.as_slice()),
            current,
        )
        .is_ok_and(|response| accepted(t.provider, &response))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (t, source, event, current);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Provider::*;

    #[test]
    fn eleven_transports_validate_requests_and_business_responses() {
        let message = Message::new("Codex", 3, "demo");
        let mut config = Config::default();
        for (k, v) in [
            ("webhookUrl", "https://example.invalid/webhook"),
            ("secret", "sign"),
            ("deviceKey", "test"),
            ("token", "test"),
            ("spt", "test"),
            ("sendKey", "SCTtest"),
            ("botToken", "1:test"),
            ("chatId", "1"),
            ("topic", "sample"),
            ("appToken", "test"),
            ("serverUrl", "https://example.invalid/subdir"),
            ("url", "http://127.0.0.1:1/test"),
            ("jsonBody", r#"{"type":"{{event}}","extra":["{{body}}"]}"#),
        ] {
            config.set(k, v)
        }
        for (provider, reply) in [
            (DingTalk, r#"{"errcode":0}"#),
            (Feishu, r#"{"code":0}"#),
            (WeCom, r#"{"errcode":0}"#),
            (Bark, r#"{"code":200}"#),
            (PushPlus, r#"{"code":200}"#),
            (WxPusher, r#"{"code":1000}"#),
            (ServerChan, r#"{"code":0}"#),
            (Telegram, r#"{"ok":true}"#),
            (Ntfy, r#"{"id":"test"}"#),
            (Gotify, r#"{"id":1}"#),
            (Custom, ""),
        ] {
            let request = config.build(provider, &message).unwrap();
            let body = String::from_utf8_lossy(request.body.as_ref().unwrap());
            assert!(body.contains("Codex"));
            if provider == Bark {
                let bark: Value = serde_json::from_str(&body).unwrap();
                assert!(bark["body"].as_str().unwrap().contains("Project: demo"));
                assert_eq!(bark["title"], "CLI-Manager · ✅ 执行完毕");
                assert!(
                    bark["body"]
                        .as_str()
                        .unwrap()
                        .contains("Codex - demo 执行完毕")
                );
            }
            if provider == DingTalk {
                assert!(request.url.query_pairs().any(|(k, _)| k == "sign"));
            }
            if provider == Feishu {
                assert!(body.contains("\"sign\""));
            }
            if provider == Custom {
                assert!(body.contains("Stop"));
            }
            assert!(accepted(provider, reply.as_bytes()));
            assert_eq!(accepted(provider, b"{}"), provider == Custom);
        }
    }

    #[test]
    fn rejects_controlled_headers_and_invalid_secrets() {
        let m = Message::new("Claude", 2, "demo");
        let mut cfg = Config::default();
        cfg.set("method", "GET");
        for raw in [
            "ftp://example.invalid",
            "https://bad@example.invalid",
            "http://example.invalid/#bad",
        ] {
            cfg.set("url", raw);
            assert!(!valid(&cfg, Custom));
        }
        cfg.set("url", "https://example.invalid");
        cfg.set("query", "a={{source}}\nb={{event}}");
        let request = cfg.build(Custom, &m).unwrap();
        assert!(request.body.is_none());
        assert_eq!(request.url.query(), Some("a=Claude&b=Notification"));
        for bad in [
            "HoSt=bad",
            "Content-Length=5",
            "Bad header=value",
            "X-Foo=bad\rX-Injected: test",
            "X-Foo={{body}}",
        ] {
            cfg.set("headers", bad);
            assert!(!valid(&cfg, Custom));
        }
        assert!(!valid(&cfg, Feishu));
        assert!(!valid(&cfg, WxPusher));
    }

    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    #[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
    fn multiline_hook_body_roundtrips_as_data_not_curl_options() -> anyhow::Result<()> {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
            time::Duration,
        };
        let server = TcpListener::bind(("127.0.0.1", 0))?;
        let mut cfg = Config::default();
        let text = "@literal\r\nurl = \"https://example.invalid/\"\n\t中文\\{{source}}";
        cfg.set("url", &format!("http://{}/test", server.local_addr()?));
        cfg.set("bodyType", "text");
        cfg.set("textBody", text);
        let mut target = Target {
            id: uuid::Uuid::new_v4().to_string(),
            name: "test".into(),
            provider: Custom,
            enabled: true,
            events: [true; 6],
            sealed: String::new(),
        };
        target.seal(&cfg).unwrap();
        assert!(!send(&target, "Claude", 3, "demo", &|| false));
        let response = std::thread::spawn(move || -> anyhow::Result<_> {
            let (mut stream, _) = server.accept()?;
            stream.set_read_timeout(Some(Duration::from_secs(4)))?;
            let mut reader = BufReader::new(&stream);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                anyhow::ensure!(reader.read_line(&mut headers)? > 0 && headers.len() < 8192);
            }
            let len: usize = headers
                .to_lowercase()
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .unwrap()
                .parse()?;
            anyhow::ensure!(len < 4096);
            let mut body = vec![0; len];
            reader.read_exact(&mut body)?;
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
            Ok(body)
        });
        assert!(send(&target, "Claude", 3, "demo", &|| true));
        assert_eq!(
            response.join().unwrap()?,
            text.replace("{{source}}", "Claude").as_bytes()
        );
        Ok(())
    }

    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    #[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
    fn saved_target_sends_summary_to_isolated_loopback() -> std::io::Result<()> {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            time::Duration,
        };
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let mut cfg = Config::default();
        cfg.set("url", &format!("http://{}/test", listener.local_addr()?));
        cfg.set("headers", "X-Test=sample");
        cfg.set(
            "jsonBody",
            r#"{"source":"{{source}}","event":"{{event}}","project":"{{project}}"}"#,
        );
        let mut target = Target {
            id: uuid::Uuid::new_v4().to_string(),
            name: "private".into(),
            provider: Custom,
            enabled: true,
            events: [true; 6],
            sealed: String::new(),
        };
        target.seal(&cfg).unwrap();
        let server = std::thread::spawn(move || -> std::io::Result<String> {
            let (mut socket, _) = listener.accept()?;
            socket.set_read_timeout(Some(Duration::from_secs(4)))?;
            let mut raw = Vec::new();
            let mut block = [0; 1024];
            while !raw.ends_with(b"}") && raw.len() < 8192 {
                let n = socket.read(&mut block)?;
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&block[..n]);
            }
            socket.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")?;
            Ok(String::from_utf8_lossy(&raw).to_string())
        });
        assert!(send(&target, "Codex", 5, "demo", &|| true));
        let request = server.join().unwrap()?;
        assert!(request.starts_with("POST /test "));
        assert!(request.contains("X-Test: sample"));
        assert!(!request.contains("private"));
        let body = request.split_once("\r\n\r\n").unwrap().1;
        assert_eq!(
            serde_json::from_str::<Value>(body).unwrap(),
            json!({"source":"Codex","event":"PermissionRequest","project":"demo"})
        );
        Ok(())
    }
}
