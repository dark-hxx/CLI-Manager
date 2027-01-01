//! Official Tap Code pairing: the phone, never this plugin, claims and collects.
use crate::{Client, View};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use url::{Host, Url};

const GRANTS: [(&str, u32); 3] = [("day", 1), ("week", 7), ("month", 30)];

#[derive(Default)]
pub struct Devices {
    pending: Option<Pairing>,
    displayed: Vec<Device>,
    rows: bool,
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
    #[serde(default, rename = "seenAt")]
    seen_at: Option<u64>,
}

impl Devices {
    pub(super) fn overview(
        &mut self,
        c: &Client,
        page: usize,
        en: bool,
        rows: bool,
    ) -> Result<View> {
        if self.base != c.base {
            *self = Self {
                base: c.base.clone(),
                ..Default::default()
            };
        }
        self.rows = rows;
        devices(c, self, page, en)
    }

    pub(super) fn poll(&self) -> Option<String> {
        self.pending.as_ref().map(|p| p.key("poll"))
    }

    pub(super) fn ensure_destination(&self, address: &str) -> Result<()> {
        ensure!(
            self.address().is_none_or(|pending| pending == address),
            "请先完成或取消当前配对，再切换地址 / Finish or cancel this pairing before switching addresses"
        );
        Ok(())
    }

    pub(super) fn disconnected(&mut self, english: bool) -> View {
        self.pending = None;
        View::new(
            if english {
                "Address changed"
            } else {
                "手机连接地址已变化"
            },
            if english {
                "Start a new pairing. Previously issued access must be revoked separately."
            } else {
                "旧二维码已隐藏，请重新发起配对。已发出的授权需在设备列表中单独撤销。"
            },
        )
        .action("device.list", if english { "Devices" } else { "查看设备" })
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
    let t = |zh: &'static str, en: &'static str| if english { en } else { zh };
    let request = command
        .strip_prefix("device.")
        .context(t("未知设备操作", "Unknown device action"))?;
    if request == "list" {
        return devices(client, state, 0, english);
    }
    if let Some(page) = request.strip_prefix("page.") {
        return devices(
            client,
            state,
            page.parse()
                .context(t("设备页码无效", "Invalid device page"))?,
            english,
        );
    }
    if let Some(id) = request.strip_prefix("revoke.") {
        let shown = state
            .displayed
            .iter()
            .find(|d| d.id == id && !d.current)
            .context(t("请刷新设备列表", "Refresh the device list"))?;
        ensure!(
            shown.can_revoke(&fetch(client)?),
            t(
                "设备已变更，未撤销授权，请刷新列表。",
                "Device changed. Nothing revoked; refresh the list."
            )
        );
        let reply = client.delete(&format!("/devices/{id}"))?;
        state.displayed.clear();
        ensure!(
            reply["revoked"] == true,
            t(
                "设备不存在或已撤销，请刷新列表",
                "Device missing or already revoked; refresh the list"
            )
        );
        return Ok(View::new(
            t("设备已撤销", "Access revoked"),
            t(
                "该设备的凭据已失效。",
                "Device credentials have been revoked.",
            ),
        )
        .action("device.list", t("查看设备", "Devices")));
    }

    // Only the network page can supply a validated QR destination. Requests
    // for pairing status still go to the authenticated desktop origin.
    if request == "pair" {
        let address = target.context(t("请先选择手机连接方式", "Select a connection method"))?;
        state.ensure_destination(&address)?;
        if state.pending.is_none() {
            let response = client.post("/pairings", json!({"by":"CLI-Manager"}))?;
            let mut pair = pairing(response, address)?;
            pair.english = english;
            let view = pair.waiting();
            state.pending = Some(pair);
            return Ok(view);
        }
    }
    let again = |zh, en| {
        View::new(t("配对已结束", "Pairing ended"), t(zh, en))
            .action("device.pair", t("重新配对", "Pair again"))
    };
    let expired_note = || {
        again(
            "配对码已过期。如已批准，请到设备列表确认授权。",
            "Pairing expired. If already approved, check the device list.",
        )
    };
    let Some(pair) = state.pending.as_mut() else {
        return Ok(again(
            "配对已失效，请重新开始。",
            "Pairing is no longer valid. Start again.",
        ));
    };
    pair.english = english;
    let action = if request == "pair" {
        "refresh"
    } else {
        let (action, id) = request
            .split_once('.')
            .context(t("无效配对操作", "Invalid pairing action"))?;
        ensure!(
            id == pair.id,
            t(
                "已切换配对，请重新核对",
                "Pairing changed. Verify it again."
            )
        );
        action
    };
    if action == "forget" {
        state.pending = None;
        return Ok(again(
            "已停止查询。未使用的配对码将自动过期；已发出的凭据须单独撤销。",
            "Stopped checking. Unused codes expire automatically. Revoke issued access separately.",
        ));
    }
    let path = format!("/pairings/{}", pair.id);
    let status = match client.get(&path) {
        Ok(status) => status,
        Err(_) if expired(pair.expires_at) => {
            state.pending = None;
            return Ok(expired_note());
        }
        Err(_) => {
            return Ok(View::new(
                t("暂时无法查询配对", "Pairing status unavailable"),
                t(
                    "请检查连接后重试。若已批准，请先查看设备列表，停止查询不会撤销授权。",
                    "Check the connection and retry. If approved, verify devices first. Stopping checks does not revoke access.",
                ),
            )
                .action(pair.key("refresh"), t("重试","Retry"))
                .action(pair.key("forget"), t("停止查询","Stop checking")));
        }
    };
    let view = match status["state"].as_str() {
        Some("waiting") if action == "cancel" => {
            client.delete(&path)?;
            again("配对已取消。", "Pairing cancelled.")
        }
        Some("waiting" | "claimed") if expired(pair.expires_at) => expired_note(),
        Some("waiting") => {
            pair.reviewed = None;
            return Ok(pair.waiting());
        }
        Some("claimed") => {
            let claim = claim(&status)?;
            if action == "reject" && pair.reviewed.as_ref() == Some(&claim) {
                client.post(&format!("{path}/reject"), json!({}))?;
                again("已拒绝该设备。", "Device rejected.")
            } else if let Some((_, days)) = GRANTS.iter().find(|(key, _)| *key == action) {
                ensure!(
                    pair.reviewed.as_ref() == Some(&claim),
                    t("请重新核对设备及数字", "Check the device and digits again")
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
        Some("approved") => {
            pair.reviewed = None;
            return Ok(pair.approved());
        }
        Some("collected") => View::new(
            t("配对完成", "Phone paired"),
            t(
                "关闭桌面应用后，保持电脑联网、内核运行即可。",
                "Keep your computer online and Core running after closing the desktop app.",
            ),
        )
        .action("device.pair", t("配对其他手机", "Pair another phone")),
        Some("rejected") => again("配对已被拒绝。", "Pairing was rejected."),
        Some("expired") => expired_note(),
        _ => {
            return Ok(View::new(
                t("无法核对配对", "Cannot verify pairing"),
                t(
                    "内核返回未知状态，未授权设备。请刷新或停止查询。",
                    "Unexpected Core state. Refresh or stop checking.",
                ),
            )
            .action(pair.key("refresh"), t("重试", "Retry"))
            .action(pair.key("forget"), t("停止查询", "Stop checking")));
        }
    };
    state.pending = None;
    Ok(view)
}

pub(crate) fn mobile_address(raw: &str) -> Result<String> {
    let url = Url::parse(raw).context("手机连接地址无效 / Invalid phone URL")?;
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
        "请先设置手机可达、指向同一内核的 HTTPS 根地址，不含路径或凭据。手机无法通过电脑的回环地址连接。 / Use a reachable HTTPS origin for the same Core, without path or credentials."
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
                format!("Grant {days} {}", if days == 1 { "day" } else { "days" })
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
    let rows: Vec<Device> = serde_json::from_value(client.get("/devices")?)
        .context("无效设备列表 / Invalid device list")?;
    ensure!(
        rows.iter()
            .all(|d| d.id.len() == 36 && d.id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')),
        "无效设备标识 / Invalid device ID"
    );
    Ok(rows)
}

fn devices(client: &Client, state: &mut Devices, page: usize, en: bool) -> Result<View> {
    state.displayed.clear();
    let rows = fetch(client)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    Ok(device_list(rows, state, page, en, now))
}

fn activity(seen: Option<u64>, now: u64, en: bool) -> String {
    let Some(seen) = seen.filter(|&time| time != 0 && time <= now) else {
        return if en { "Unknown" } else { "未知" }.into();
    };
    let minutes = (now - seen) / 60_000;
    match (minutes, en) {
        (0, true) => "Just now".into(),
        (0, false) => "刚刚".into(),
        (1..60, true) => format!("{minutes}m ago"),
        (1..60, false) => format!("{minutes} 分钟前"),
        (60..1440, true) => format!("{}h ago", minutes / 60),
        (60..1440, false) => format!("{} 小时前", minutes / 60),
        (_, true) => format!("{}d ago", minutes / 1440),
        (_, false) => format!("{} 天前", minutes / 1440),
    }
}

fn device_list(
    mut rows: Vec<Device>,
    state: &mut Devices,
    page: usize,
    en: bool,
    now: u64,
) -> View {
    const SIZE: usize = 5;
    rows.sort_by(|a, b| b.seen_at.cmp(&a.seen_at).then(a.id.cmp(&b.id)));

    let count = rows.len();
    let pages = count.div_ceil(SIZE).max(1);
    let page = page.min(pages - 1);
    state.displayed = rows.into_iter().skip(page * SIZE).take(SIZE).collect();
    let mut body = match (count, en) {
        (0, true) => "No paired devices yet.".into(),
        (0, false) => "暂无已授权设备。".into(),
        (_, true) => format!("{count} devices · Last seen"),
        (_, false) => format!("共 {count} 台 · 最近活动"),
    };
    if pages > 1 {
        body.push_str(&format!(" · {}/{pages}", page + 1));
    }
    let mut view = View::new(
        if en {
            "Authorized devices"
        } else {
            "已授权设备"
        },
        "",
    );
    if state.rows && count > 0 {
        view.0.title.push_str(&format!("  ·  {count}"));
        body = if pages > 1 {
            format!("{} / {pages}", page + 1)
        } else {
            String::new()
        };
    }
    for d in &state.displayed {
        let current = match (d.current, en) {
            (true, true) => " (this device)",
            (true, false) => "（本机）",
            _ => "",
        };
        let name = display_name(&d.name);
        let name = if name.trim().is_empty() {
            if en {
                "Unnamed device"
            } else {
                "未命名设备"
            }
        } else {
            name.trim()
        };
        let seen = activity(d.seen_at, now, en);
        let action = (!d.current).then(|| format!("device.revoke.{}", d.id));
        if state.rows {
            let duplicate = state
                .displayed
                .iter()
                .any(|other| other.id != d.id && display_name(&other.name).trim() == name);
            let suffix = if duplicate {
                format!(" · {}", &d.id[..8])
            } else {
                String::new()
            };
            view.2.rows.push(crate::sdk::DashboardRow {
                label: format!("{name}{current}{suffix}"),
                value: seen,
                action: action.clone(),
                copy: false,
                copy_value: None,
                inline: Vec::new(),
                status: None,
            });
        } else {
            body.push_str(&format!("\n{name}{current} · {} · {seen}", &d.id[..8]));
        }
        if let Some(id) = action {
            view = view.confirm(
                id,
                format!(
                    "{} {name} · {}",
                    if en { "Revoke" } else { "撤销授权" },
                    &d.id[..8]
                ),
            );
        }
    }
    view.0.body = body;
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
    view.action(
        format!("device.page.{page}"),
        if en { "Refresh" } else { "刷新设备" },
    )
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
        let mut state = Devices {
            pending: Some(pending),
            ..Default::default()
        };
        assert!(state.ensure_destination(&address).is_ok());
        assert!(state.ensure_destination("https://other.invalid").is_err());
        let warning = state.disconnected(true);
        assert!(warning.0.qr.is_none());
        assert!(state.poll().is_none());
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
    fn device_list_shows_last_seen_without_exposing_any_tokens() -> Result<()> {
        let mut state = Devices::default();
        let rows = serde_json::from_value(json!([
            {"id":"aabbccdd","name":"Other","current":false,"seenAt":10,"tokenLabel":"not shown"},
            {"id":"aabbccde","name":"Local","current":true,"seenAt":60000}
        ]))?;
        let view = device_list(rows, &mut state, 12, true, 60011);
        assert!(
            view.0
                .body
                .contains("Local (this device) · aabbccde · Just now")
        );
        assert!(view.0.body.contains("Other · aabbccdd · 1m ago"));
        assert!(!view.0.body.contains("not shown"));
        assert_eq!(state.displayed[0].id, "aabbccde");
        assert!(
            view.0
                .actions
                .iter()
                .any(|a| a.id == "device.revoke.aabbccdd" && a.confirm)
        );
        assert!(
            !view
                .0
                .actions
                .iter()
                .any(|a| a.id == "device.revoke.aabbccde")
        );
        assert_eq!(activity(Some(8), 7, false), "未知");
        let empty = device_list(vec![], &mut state, 0, false, 0);
        assert!(empty.0.body.contains("暂无"));
        assert!(state.displayed.is_empty());
        Ok(())
    }

    #[test]
    fn same_name_devices_remain_distinct_without_a_revoke_button_on_self() {
        let mut state = Devices {
            rows: true,
            ..Default::default()
        };
        let rows = ["11111111", "22222222", "33333333"]
            .into_iter()
            .map(|id| Device {
                id: id.to_string(),
                name: if id == "33333333" { "Tablet" } else { "Phone" }.into(),
                current: id == "11111111",
                seen_at: None,
            })
            .collect();
        let view = device_list(rows, &mut state, 0, false, 0);
        assert!(view.0.body.is_empty());
        assert!(view.2.rows[0].action.is_none());
        assert!(view.2.rows[1].label.contains("22222222"));
        assert_eq!(
            view.2.rows[1].action.as_deref(),
            Some("device.revoke.22222222")
        );
        assert_eq!(view.2.rows[2].label, "Tablet");
    }

    #[test]
    fn revoke_is_bound_to_the_exact_non_current_device() {
        let row = |id: &str, name: &str, current| Device {
            id: id.into(),
            name: name.into(),
            current,
            seen_at: None,
        };
        let shown = row("a", "phone", false);
        assert!(!shown.can_revoke(&[row("a", "phone", true)]));
        assert!(!shown.can_revoke(&[row("b", "phone", false), row("a", "other", false)]));
        assert!(shown.can_revoke(&[row("a", "phone", false)]));
    }
}
