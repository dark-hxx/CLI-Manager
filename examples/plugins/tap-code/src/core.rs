use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::{Method, blocking::Client as Http};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    time::Duration,
};
use url::{Host, Url};

#[derive(Debug)]
pub enum ConnectionIssue {
    Refused,
    Timeout,
    Unauthorized,
}
impl std::fmt::Display for ConnectionIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Refused => "内核拒绝连接，请检查服务和端口 / Connection refused",
            Self::Timeout => "内核响应超时，请刷新确认状态 / Core timeout",
            Self::Unauthorized => "设备令牌无效、已撤销或权限不足 / Device authorization failed",
        })
    }
}
impl std::error::Error for ConnectionIssue {}

const CONFIG: &str = "connection.dpapi";
const MIN_CORE_LEVEL: u64 = 1;
const CLIENT_LEVEL: u64 = 1;

fn compatible(info: &Value) -> bool {
    let compat = &info["compat"];
    info["protocolVersion"] == 1
        && compat["coreApiLevel"]
            .as_u64()
            .is_some_and(|level| level >= MIN_CORE_LEVEL)
        && compat["minClientLevel"]
            .as_u64()
            .is_some_and(|level| (1..=CLIENT_LEVEL).contains(&level))
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Client {
    pub base: String,
    pub token: String,
    pub mobile: Option<String>,
    backend: String,
    #[serde(skip, default = "http")]
    http: Option<Http>,
    pub bindings: BTreeMap<u64, Binding>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Binding {
    pub project: String,
    pub name: String,
    // Compatibility only: round-trip legacy fields on reauthorization and binding saves.
    pub session: Option<String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, String>,
    #[serde(default)]
    pub sources: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub core_choices: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mappings: BTreeMap<String, BTreeMap<u64, String>>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub follow: BTreeSet<String>,
}

fn http() -> Option<Http> {
    Http::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(2100))
        .build()
        .ok()
}

pub fn address(raw: &str) -> Result<String> {
    let u = Url::parse(raw.trim()).context("地址无效")?;
    let local = match u.host() {
        Some(Host::Ipv4(a)) => a.is_loopback(),
        Some(Host::Ipv6(a)) => a.is_loopback(),
        _ => false,
    };
    ensure!(
        u.host().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && u.path() == "/"
            && (u.scheme() == "https" || (local && u.scheme() == "http"))
            && u.as_str().len() <= 180,
        "请用 HTTPS 根地址；HTTP 仅限 127.0.0.1 或 [::1]"
    );
    Ok(u.origin().ascii_serialization())
}

pub fn key(value: &Value) -> Result<&str> {
    let id = value.as_str().context("缺少标识")?;
    ensure!(
        (1..=128).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "标识不合法"
    );
    Ok(id)
}

impl Client {
    pub fn login(base: String, token: String) -> Result<Self> {
        ensure!(
            !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic()),
            "请粘贴有效的 Core 设备令牌"
        );
        let mut client = Self {
            base: address(&base)?,
            token,
            mobile: None,
            backend: String::new(),
            http: http(),
            bindings: BTreeMap::new(),
        };
        let info = client.info()?;
        client.backend = key(&info["backendId"])?.to_owned();
        if let Some(old) = Self::load()? {
            ensure!(
                old.backend == client.backend,
                "内核身份已变更，原有绑定未修改。切换内核请先清除旧连接。"
            );
            client.bindings = old.bindings;
            client.mobile = old.mobile;
        }
        client.save()?;
        Ok(client)
    }
    pub fn load() -> Result<Option<Self>> {
        if !std::path::Path::new(CONFIG).try_exists()? {
            return Ok(None);
        }
        ensure!(
            fs::symlink_metadata(CONFIG)?.is_file() && fs::metadata(CONFIG)?.len() <= 1 << 20,
            "设置文件异常"
        );
        Ok(Some(serde_json::from_slice(&crypt(
            fs::read(CONFIG)?,
            false,
        )?)?))
    }
    pub fn save(&self) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(".")?;
        let bytes = crypt(serde_json::to_vec(self)?, true)?;
        ensure!(bytes.len() <= 1 << 20, "设置过大");
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(CONFIG).context("保存连接失败")?;
        Ok(())
    }
    pub fn forget() -> Result<()> {
        match fs::remove_file(CONFIG) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => bail!("无法清除连接，请检查文件权限"),
        }
    }
    pub fn info(&self) -> Result<Value> {
        let info = self.get("/info")?;
        ensure!(
            compatible(&info),
            "内核与插件的协议不兼容，请检查更新 / Incompatible Core or plugin"
        );
        ensure!(
            self.backend.is_empty() || info["backendId"] == self.backend,
            "内核身份已变化，请核对连接 / Core identity changed"
        );
        Ok(info)
    }
    fn request(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let mut req = self
            .http
            .as_ref()
            .context("网络初始化失败")?
            .request(method, format!("{}/api/v1{path}", self.base))
            .bearer_auth(&self.token);
        if let Some(body) = body {
            req = req.json(&body);
        }
        let response = req.send().map_err(|err| {
            if err.is_timeout() {
                return anyhow!(ConnectionIssue::Timeout);
            }
            let mut cause = std::error::Error::source(&err);
            while let Some(e) = cause {
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == std::io::ErrorKind::ConnectionRefused)
                {
                    return anyhow!(ConnectionIssue::Refused);
                }
                cause = e.source();
            }
            anyhow!("无法连接，请检查网络、地址或证书 / Check network, address or certificate")
        })?;
        match response.status().as_u16() {
            200..=299 => (),
            401 | 403 => bail!(ConnectionIssue::Unauthorized),
            409 => bail!("状态或控制权已改变，请刷新"),
            code => bail!("Core 请求失败 · HTTP {code}"),
        }
        let mut bytes = Vec::new();
        response
            .take(2_097_153)
            .read_to_end(&mut bytes)
            .context("响应中断")?;
        ensure!(bytes.len() <= 2_097_152, "Core 响应过大");
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes).context("Core 响应格式不兼容")
    }
    pub fn get(&self, path: &str) -> Result<Value> {
        self.request(Method::GET, path, None)
    }
    pub fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::POST, path, Some(body))
    }
    pub fn delete(&self, path: &str) -> Result<Value> {
        self.request(Method::DELETE, path, None)
    }
    #[cfg(all(windows, test))]
    pub fn terminate(&self, id: &str) -> Result<()> {
        self.post(&format!("/sessions/{id}/terminate"), serde_json::json!({}))?;
        Ok(())
    }
}

#[cfg(windows)]
pub(crate) fn crypt(mut bytes: Vec<u8>, protect: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
    let src = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_mut_ptr(),
    };
    let mut result = CRYPT_INTEGER_BLOB::default();
    // DPAPI current user only. Buffers live through both synchronous calls.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &src,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        } else {
            CryptUnprotectData(
                &src,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        };
        ensure!(
            ok != 0 && !result.pbData.is_null(),
            "无法使用当前 Windows 用户保护或读取连接"
        );
        let data = std::slice::from_raw_parts_mut(result.pbData, result.cbData as usize);
        let out = data.to_vec();
        data.fill(0);
        LocalFree(result.pbData.cast());
        Ok(out)
    }
}

#[cfg(not(windows))]
fn crypt(_: Vec<u8>, _: bool) -> Result<Vec<u8>> {
    bail!("需要 Windows DPAPI")
}

#[test]
fn compatibility_checks_both_minimum_levels_and_protocol() {
    use serde_json::json;
    let info = |level: Value, min: Value| json!({"protocolVersion": 1, "compat": {"coreApiLevel": level, "minClientLevel": min}});
    for level in [1, 2, 3] {
        assert!(compatible(&info(json!(level), json!(1))));
    }
    for invalid in [json!(0), json!(-1), json!("1"), Value::Null] {
        assert!(!compatible(&info(invalid.clone(), json!(1))));
        assert!(!compatible(&info(json!(2), invalid)));
    }
    assert!(!compatible(&info(json!(2), json!(2))));
    assert!(!compatible(&json!({"protocolVersion": 1})));
    let mut next = info(json!(2), json!(1));
    next["protocolVersion"] = json!(2);
    assert!(!compatible(&next));
}

#[test]
fn endpoints_are_origins_only() {
    for s in [
        "http://0.0.0.0",
        "http://example.org",
        "https://a@b",
        "https://b/path",
        "https://a?token",
    ] {
        assert!(address(s).is_err());
    }
    assert_eq!(address("http://[::1]:3234/").unwrap(), "http://[::1]:3234");
    assert_eq!(
        address("https://example.org/").unwrap(),
        "https://example.org"
    );
}
