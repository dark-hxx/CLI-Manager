//! Official Tap Code pairing: the phone, never this plugin, claims and collects.
use crate::{Client, View};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use url::{Host, Url};

const GRANTS: [(&str, u32); 3] = [("day", 1), ("week", 7), ("month", 30)];

#[derive(Default)]
pub struct Devices {
    pending: Option<Pairing>,
    displayed: Vec<Device>,
    base: String,
}

#[derive(Deserialize)]
struct Pairing {
    id: String,
    code: String,
    short: String,
    #[serde(rename = "expiresAt")]
    expires_at: u64,
    #[serde(skip)]
    english: bool,
    #[serde(skip)]
    address: String,
    #[serde(skip)]
    reviewed: Option<Claim>,
}

#[derive(Deserialize, PartialEq)]
struct Claim {
    name: String,
    check: String,
}

#[derive(Deserialize)]
struct Device {
    id: String,
    name: String,
    current: bool,
}

impl Devices {
    pub(super) fn overview(&mut self, c: &Client, page: usize, en: bool) -> Result<View> {
        if self.base != c.base {
            *self = Self {
                base: c.base.clone(),
                ..Default::default()
            };
        }
        devices(c, self, page, en)
    }

    pub(super) fn poll(&self) -> Option<String> {
        self.pending.as_ref().map(|p| p.key("poll"))
    }

    pub(super) fn address(&self) -> Option<&str> {
        self.pending.as_ref().map(|pair| pair.address.as_str())
    }
}

pub(super) fn command(
    client: &Client,
    command: &str,
    state: &mut Devices,
    target: Option<String>,
    english: bool,
) -> Result<View> {
    if state.base != client.base {
        *state = Devices {
            base: client.base.clone(),
            ..Default::default()
        };
    }
    let request = command.strip_prefix("device.").context("未知设备操作")?;
    if request == "list" {
        return devices(client, state, 0, english);
    }
    if let Some(page) = request.strip_prefix("page.") {
        return devices(
            client,
            state,
            page.parse().context("设备页码无效")?,
            english,
        );
    }
    if let Some(id) = request.strip_prefix("revoke.") {
        let shown = state
            .displayed
            .iter()
            .find(|d| d.id == id && !d.current)
            .context("请重新查看设备列表")?;
        ensure!(
            shown.can_revoke(&fetch(client)?),
            "设备已变更，请重新查看列表"
        );
        let reply = client.delete(&format!("/devices/{id}"))?;
        state.displayed.clear();
        ensure!(reply["revoked"] == true, "设备不存在或已撤销，请刷新列表");
        return Ok(
            View::new("设备已撤销", "该设备的凭据已失效。").action("device.list", "查看设备")
        );
    }

    // Only the network page can supply a validated QR destination. Requests
    // for pairing status still go to the authenticated desktop origin.
    if request == "pair" {
        let address = target.context("请先选择手机连接方式")?;
        if let Some(pair) = state.pending.as_mut() {
            pair.address = address;
        } else {
            let response = client.post("/pairings", json!({"by":"FarDock"}))?;
            let mut pair = pairing(response, address)?;
            pair.english = english;
            let view = pair.waiting();
            state.pending = Some(pair);
            return Ok(view);
        }
    }
    let Some(pair) = state.pending.as_mut() else {
        return Ok(again("配对已失效，请重新开始。"));
    };
    pair.english = english;
    let action = if request == "pair" {
        "refresh"
    } else {
        let (action, id) = request.split_once('.').context("无效配对操作")?;
        ensure!(id == pair.id, "已切换配对，请重新核对");
        action
    };
    if action == "forget" {
        state.pending = None;
        return Ok(again(
            "已停止查询。未使用的配对码将自动过期；已发出的凭据须单独撤销。",
        ));
    }
    let path = format!("/pairings/{}", pair.id);
    let status = match client.get(&path) {
        Ok(status) => status,
        Err(_) if expired(pair.expires_at) => {
            state.pending = None;
            return Ok(again("配对码已过期。如已批准，请到设备列表确认授权。"));
        }
        Err(_) => {
            return Ok(View::new("暂时无法查询配对", "可能已过期或连接中断。如果已批准，请先查看设备列表。重新开始不会撤销已发出的凭据。")
                .action(pair.key("refresh"), "重试")
                .action("device.list", "查看设备")
                .action(pair.key("forget"), "放弃查询"));
        }
    };
    let view = match status["state"].as_str() {
        Some("waiting") if action == "cancel" => {
            client.delete(&path)?;
            again("配对已取消。")
        }
        Some("waiting" | "claimed") if expired(pair.expires_at) => {
            again("配对码已过期，请重新配对。")
        }
        Some("waiting") => return Ok(pair.waiting()),
        Some("claimed") => {
            let claim = claim(&status)?;
            if action == "reject" && pair.reviewed.as_ref() == Some(&claim) {
                client.post(&format!("{path}/reject"), json!({}))?;
                again("已拒绝该设备。")
            } else if let Some((_, days)) = GRANTS.iter().find(|(key, _)| *key == action) {
                ensure!(
                    pair.reviewed.as_ref() == Some(&claim),
                    "请重新核对设备及数字"
                );
                client.post(&format!("{path}/approve"), json!({"validDays":days}))?;
                pair.reviewed = None;
                return Ok(pair.approved());
            } else {
                let view = pair.review(&claim);
                pair.reviewed = Some(claim);
                return Ok(view);
            }
        }
        Some("approved") => return Ok(pair.approved()),
        Some("collected") => {
            View::new("配对完成", "手机已使用独立设备凭据连接。").action("device.list", "管理设备")
        }
        Some("rejected") => again("配对已被拒绝。"),
        Some("expired") => again("配对码已过期。如已批准，请到设备列表确认授权。"),
        _ => bail!("内核返回未知配对状态"),
    };
    state.pending = None;
    Ok(view)
}

pub(crate) fn mobile_address(raw: &str) -> Result<String> {
    let url = Url::parse(raw).context("手机连接地址无效")?;
    let remote = match url.host() {
        Some(Host::Domain(d)) => {
            let name = d.trim_end_matches('.');
            name != "localhost" && !name.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => !ip.is_loopback() && !ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => {
            !ip.is_loopback()
                && !ip.is_unspecified()
                && ip
                    .to_ipv4_mapped()
                    .is_none_or(|ip| !ip.is_loopback() && !ip.is_unspecified())
        }
        None => false,
    };
    ensure!(
        remote
            && url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && url.as_str().len() <= 360,
        "请先设置手机可达、指向同一内核的 HTTPS 根地址，不含路径或凭据。手机无法通过电脑的回环地址连接。"
    );
    Ok(url.origin().ascii_serialization())
}

fn expired(deadline: u64) -> bool {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .is_ok_and(|d| d.as_millis() >= deadline.into())
}

fn pairing(reply: Value, address: String) -> Result<Pairing> {
    let mut pair: Pairing = serde_json::from_value(reply).context("内核返回无效配对")?;
    for key in [&pair.code, &pair.id] {
        ensure!(
            key.len() == 32
                && key
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "无效配对标识"
        );
    }
    ensure!(
        pair.short.len() == 8
            && pair
                .short
                .bytes()
                .all(|b| b"23456789ABCDEFGHJKMNPQRSTUVWXYZ".contains(&b)),
        "无效短码"
    );
    ensure!(
        pair.expires_at > 0 && pair.expires_at <= 9_999_999_999_999,
        "无效配对期限"
    );
    pair.address = address;
    Ok(pair)
}

fn claim(status: &Value) -> Result<Claim> {
    let claim: Claim =
        serde_json::from_value(status["claim"].clone()).context("缺少设备核对信息")?;
    ensure!(
        !claim.name.trim().is_empty()
            && claim.check.len() == 4
            && claim.check.bytes().all(|b| b.is_ascii_digit()),
        "无效的设备或核对数字"
    );
    Ok(claim)
}

impl Pairing {
    fn key(&self, action: &str) -> String {
        format!("device.{action}.{}", self.id)
    }

    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }

    fn waiting(&self) -> View {
        let hint = self.t(
            "在手机 Tap Code 选择「用配对码登录 → 扫描二维码」，或输入下方地址和短码。",
            "In Tap Code on your phone, scan this QR or enter the address and short code.",
        );
        let body = format!(
            "{hint}\n{}\n{}-{}",
            self.address,
            &self.short[..4],
            &self.short[4..]
        );
        View::new(self.t("手机扫码配对", "Pair your phone"), body)
            .qr(self.qr())
            .expires(self.expires_at)
            .poll(self.key("poll"))
            .action(
                "lan.access",
                self.t("连接方式与局域网设置", "Connection & LAN settings"),
            )
            .action(
                "device.list",
                self.t("管理已授权设备", "Authorized devices"),
            )
            .action(
                self.key("refresh"),
                self.t("刷新配对状态", "Refresh status"),
            )
            .action(self.key("cancel"), self.t("取消配对", "Cancel pairing"))
    }

    fn qr(&self) -> String {
        // The official mobile app reads a lowercase long code from the fragment.
        format!("{}/#/pair/{}", self.address, self.code)
    }

    fn review(&self, claim: &Claim) -> View {
        let hint = self.t("仅在双方数字相同时允许。手机可访问整个内核，包括其他项目和会话。","Match these four digits on both devices. The phone will have access to all Core projects and sessions.");
        let mut view = View::new(
            self.t("核对手机", "Review phone"),
            format!(
                "{}   ·   {}\n{hint}",
                claim.check,
                display_name(&claim.name)
            ),
        )
        .expires(self.expires_at)
        .poll(self.key("poll"))
        .action(self.key("reject"), self.t("拒绝配对", "Reject"));
        for (id, days) in GRANTS {
            let label = if self.english {
                format!("Digits match · Grant access for {days} day(s)")
            } else {
                format!("数字一致，允许 {days} 天")
            };
            view = view.confirm(self.key(id), label);
        }
        view
    }

    fn approved(&self) -> View {
        View::new(
            self.t("已批准，等待手机连接", "Approved · Waiting for phone"),
            self.t(
                "保持手机配对页打开，连接后自动更新。如需取消授权，请在设备列表中撤销。",
                "Keep the phone pairing screen open. You can revoke access in the device list.",
            ),
        )
        .poll(self.key("poll"))
        .action(
            self.key("refresh"),
            self.t("刷新连接状态", "Refresh status"),
        )
        .action("device.list", self.t("管理设备", "Manage devices"))
    }
}

fn again(message: &str) -> View {
    View::new("配对已结束", message)
        .action("device.pair", "重新配对")
        .action("device.list", "管理设备")
}

fn display_name(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_control() &&
        !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(18).collect()
}

impl Device {
    fn can_revoke(&self, fresh: &[Device]) -> bool {
        !self.current
            && fresh
                .iter()
                .any(|d| d.id == self.id && !d.current && d.name == self.name)
    }
}

fn fetch(client: &Client) -> Result<Vec<Device>> {
    let rows: Vec<Device> =
        serde_json::from_value(client.get("/devices")?).context("无效设备列表")?;
    ensure!(
        rows.iter()
            .all(|d| d.id.len() == 36 && d.id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')),
        "无效设备标识"
    );
    Ok(rows)
}

fn devices(client: &Client, state: &mut Devices, page: usize, en: bool) -> Result<View> {
    const SIZE: usize = 5;
    let mut rows = fetch(client)?;
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    let count = rows.len();
    let pages = count.div_ceil(SIZE).max(1);
    let page = page.min(pages - 1);
    state.displayed = rows.into_iter().skip(page * SIZE).take(SIZE).collect();
    let mut body = if en {
        format!("{count} devices · Page {}/{pages}", page + 1)
    } else {
        format!("共 {count} 台 · 第 {}/{pages} 页", page + 1)
    };
    for d in state.displayed.iter().filter(|d| d.current) {
        body.push_str(&format!(
            "\n{} · {} · {}",
            if en { "This device" } else { "当前设备" },
            display_name(&d.name),
            &d.id[..8]
        ));
    }
    let mut view = View::new(if en { "Devices" } else { "已授权设备" }, body);
    for d in state.displayed.iter().filter(|d| !d.current) {
        view = view.confirm(
            format!("device.revoke.{}", d.id),
            format!(
                "{} {} · {}",
                if en { "Revoke" } else { "撤销" },
                display_name(&d.name),
                &d.id[..8]
            ),
        );
    }
    if page > 0 {
        view = view.action(
            format!("device.page.{}", page - 1),
            if en { "Previous" } else { "上一页" },
        );
    }
    if page + 1 < pages {
        view = view.action(
            format!("device.page.{}", page + 1),
            if en { "Next" } else { "下一页" },
        );
    }
    Ok(view
        .action(
            format!("device.page.{page}"),
            if en { "Refresh" } else { "刷新设备" },
        )
        .action("phone", "手机配对与设备"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_uses_only_the_mobile_origin_and_temporary_long_code() -> Result<()> {
        let address = mobile_address("https://phone.example.org:8443/")?;
        let code = "ef".repeat(16);
        let mut response = json!({
            "id":"ab".repeat(16), "code":code, "short":"ABCD2345",
            "token":"not-in-qr","expiresAt":1_800_000_000_000_u64
        });
        let pending = pairing(response.clone(), address.clone())?;
        assert_eq!(
            pending.qr(),
            format!("https://phone.example.org:8443/#/pair/{code}")
        );
        assert!(!pending.key("refresh").contains(&code));
        let view = pending.waiting();
        assert!(view.0.body.contains("ABCD-2345"));
        assert!(!view.0.body.contains(&code));
        assert_eq!(view.1.expires_at, Some(1_800_000_000_000));
        assert_eq!(view.1.poll, Some(pending.key("poll")));
        assert!(!pending.key("poll").contains(&code));
        for (key, invalid) in [
            ("expiresAt", json!(0)),
            ("short", json!("ABCD234")),
            ("short", json!("ABCD0000")),
        ] {
            let mut bad = response.clone();
            bad[key] = invalid;
            assert!(pairing(bad, address.clone()).is_err());
        }
        response["code"] = json!("?query");
        assert!(pairing(response, address).is_err());
        Ok(())
    }

    #[test]
    fn insecure_and_misleading_mobile_targets_are_rejected() {
        for raw in [
            "http://phone.example.org",
            "https://127.1",
            "https://[::1]",
            "https://[::ffff:127.0.0.1]",
            "https://foo.localhost.",
            "https://secret@phone.example.org",
            "https://phone.example.org/#secret",
            "https://phone.example.org/?token=secret",
            "https://phone.example.org/proxy",
        ] {
            assert!(mobile_address(raw).is_err());
        }
    }

    #[test]
    fn claims_require_all_four_digits_and_names_do_not_inject_lines() -> Result<()> {
        let mut status = json!({"claim":{"name":"Phone\n\u{202e}","check":"0032"}});
        let device = claim(&status)?;
        assert_eq!(device.check, "0032");
        assert_eq!(display_name(&device.name), "Phone");
        status["claim"]["check"] = json!("032");
        assert!(claim(&status).is_err());
        Ok(())
    }

    #[test]
    fn revoke_is_bound_to_the_exact_non_current_device() {
        let row = |id: &str, name: &str, current| Device {
            id: id.into(),
            name: name.into(),
            current,
        };
        let shown = row("a", "phone", false);
        assert!(!shown.can_revoke(&[row("a", "phone", true)]));
        assert!(!shown.can_revoke(&[row("b", "phone", false), row("a", "other", false)]));
        assert!(shown.can_revoke(&[row("a", "phone", false)]));
    }
}
