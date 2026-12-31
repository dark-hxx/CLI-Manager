//! Authorized device registry (`devices.json`), live connection revocation,
//! and rate-limited one-time pairing sessions.
#![allow(dead_code)]

use crate::tls::{self, pubkey_fingerprint_short, write_secret_file};
use anyhow::{Result, ensure};
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::watch;

pub const PAIR_MAX_ATTEMPTS: u32 = 5;
pub const PAIR_COOLDOWN: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRecord {
    pub id: String,
    pub name: String,
    pub pubkey_hex: String,
    pub fingerprint_short: String,
    pub paired_at_ms: i64,
    pub last_seen_ms: i64,
    #[serde(default)]
    pub read_only: bool,
    /// 最近一次连入的来源地址，旧记录没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ip: Option<String>,
    /// 本机给它起的备注名；电脑名照常更新到 `name`，不会冲掉这里。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
}

impl DeviceRecord {
    pub fn display_name(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct DevicesFile {
    devices: Vec<DeviceRecord>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn hex_encode_32(bytes: &[u8; 32]) -> String {
    let mut s = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn hex_decode_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

pub struct DeviceStore {
    file: PathBuf,
    devices: Vec<DeviceRecord>,
    pub authorized_pks: Arc<RwLock<HashSet<[u8; 32]>>>,
    active_conns: HashMap<String, Vec<(u64, watch::Sender<bool>)>>,
    next_conn_id: u64,
}

impl DeviceStore {
    pub fn load(data_dir: &Path) -> Result<Self> {
        let file = data_dir.join("devices.json");
        let devices = if file.exists() {
            let parsed: DevicesFile = serde_json::from_slice(&fs::read(&file)?)?;
            parsed.devices
        } else {
            Vec::new()
        };
        let mut pks = HashSet::new();
        for d in &devices {
            if let Some(pk) = hex_decode_32(&d.pubkey_hex) {
                pks.insert(pk);
            }
        }
        Ok(Self {
            file,
            devices,
            authorized_pks: Arc::new(RwLock::new(pks)),
            active_conns: HashMap::new(),
            next_conn_id: 1,
        })
    }

    fn save(&self) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&DevicesFile {
            devices: self.devices.clone(),
        })?;
        write_secret_file(&self.file, &bytes)
    }

    pub fn list(&self) -> &[DeviceRecord] {
        &self.devices
    }

    pub fn find_by_pk(&self, pk: &[u8; 32]) -> Option<&DeviceRecord> {
        let hex = hex_encode_32(pk);
        self.devices.iter().find(|d| d.pubkey_hex == hex)
    }

    pub fn register(&mut self, pk: [u8; 32], name: &str) -> Result<DeviceRecord> {
        let pk_hex = hex_encode_32(&pk);
        let ts = now_ms();
        if let Some(existing) = self.devices.iter_mut().find(|d| d.pubkey_hex == pk_hex) {
            existing.name = clean_name(name);
            existing.last_seen_ms = ts;
            let rec = existing.clone();
            self.save()?;
            return Ok(rec);
        }
        let rec = DeviceRecord {
            id: format!("dev-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]),
            name: clean_name(name),
            pubkey_hex: pk_hex,
            fingerprint_short: pubkey_fingerprint_short(&pk),
            paired_at_ms: ts,
            last_seen_ms: ts,
            read_only: false,
            last_ip: None,
            alias: None,
        };
        self.devices.push(rec.clone());
        self.authorized_pks
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(pk);
        self.save()?;
        Ok(rec)
    }

    /// 记下连入或断开的时间。只用于显示，写盘失败不影响连接。
    pub fn touch(&mut self, device_id: &str, ip: Option<IpAddr>) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.id == device_id) {
            d.last_seen_ms = now_ms();
            if let Some(ip) = ip {
                d.last_ip = Some(ip.to_canonical().to_string());
            }
            let _ = self.save();
        }
    }

    /// 对端每次连上都会报电脑名，改名后不必重新配对。
    pub fn rename(&mut self, device_id: &str, name: &str) {
        let name = clean_name(name);
        if let Some(d) = self.devices.iter_mut().find(|d| d.id == device_id)
            && d.name != name
        {
            d.name = name;
            let _ = self.save();
        }
    }

    /// 设置备注名，留空则恢复显示电脑名。
    pub fn set_alias(&mut self, device_id: &str, alias: &str) -> Result<bool> {
        let Some(dev) = self.devices.iter_mut().find(|d| d.id == device_id) else {
            return Ok(false);
        };
        let alias = clean_alias(alias).filter(|a| *a != dev.name);
        let old = std::mem::replace(&mut dev.alias, alias);
        if let Err(e) = self.save() {
            if let Some(dev) = self.devices.iter_mut().find(|d| d.id == device_id) {
                dev.alias = old;
            }
            return Err(e);
        }
        Ok(true)
    }

    pub fn register_connection(&mut self, device_id: &str) -> (u64, watch::Receiver<bool>) {
        let conn_id = self.next_conn_id;
        self.next_conn_id += 1;
        let (tx, rx) = watch::channel(false);
        self.active_conns
            .entry(device_id.to_owned())
            .or_default()
            .push((conn_id, tx));
        (conn_id, rx)
    }

    pub fn unregister_connection(&mut self, device_id: &str, conn_id: u64) {
        if let Some(list) = self.active_conns.get_mut(device_id) {
            list.retain(|(id, _)| *id != conn_id);
            if list.is_empty() {
                self.active_conns.remove(device_id);
                self.touch(device_id, None);
            }
        }
    }

    pub fn is_online(&self, device_id: &str) -> bool {
        self.active_conns
            .get(device_id)
            .is_some_and(|list| !list.is_empty())
    }

    pub fn is_read_only(&self, device_id: &str) -> bool {
        self.devices
            .iter()
            .find(|d| d.id == device_id)
            .is_some_and(|d| d.read_only)
    }

    pub fn kick_connections(&mut self, device_id: &str) {
        if let Some(conns) = self.active_conns.remove(device_id) {
            for (_, tx) in conns {
                let _ = tx.send(true);
            }
            self.touch(device_id, None);
        }
    }

    pub fn set_read_only(&mut self, device_id: &str, read_only: bool) -> Result<bool> {
        let Some(dev) = self.devices.iter_mut().find(|d| d.id == device_id) else {
            return Ok(false);
        };
        dev.read_only = read_only;
        self.save()?;
        if read_only {
            self.kick_connections(device_id);
        }
        Ok(true)
    }

    /// Remove device from persistent registry, revoke its TLS public key,
    /// and immediately signal every active connection to terminate.
    pub fn revoke(&mut self, device_id: &str) -> Result<bool> {
        let Some(pos) = self.devices.iter().position(|d| d.id == device_id) else {
            return Ok(false);
        };
        let removed = self.devices.remove(pos);
        if let Some(pk) = hex_decode_32(&removed.pubkey_hex) {
            self.authorized_pks
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&pk);
        }
        if let Some(conns) = self.active_conns.remove(device_id) {
            for (_, tx) in conns {
                let _ = tx.send(true);
            }
        }
        self.save()?;
        Ok(true)
    }
}

/// 用户起的名字：去掉宿主会拒绝的控制字符和双向控制符，最长 64 字节；空白返回 None。
pub fn clean_alias(raw: &str) -> Option<String> {
    let visible: String = raw
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}'
                    | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect();
    let mut out = String::new();
    for ch in visible.trim().chars() {
        if out.len() + ch.len_utf8() > 64 {
            break;
        }
        out.push(ch);
    }
    let out = out.trim_end();
    (!out.is_empty()).then(|| out.to_owned())
}

fn clean_name(raw: &str) -> String {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    let mut out = String::new();
    for ch in trimmed.chars() {
        if out.len() + ch.len_utf8() > 64 {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() {
        "clim-client".into()
    } else {
        out
    }
}

struct ActivePair {
    code: String,
    expires_at: Instant,
    expires_at_ms: i64,
    attempts: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PasswordMode {
    #[default]
    Temp,
    Fixed,
}

pub struct AccessPassword {
    pub mode: PasswordMode,
    pub value: String,
}

pub fn random_8_digit_code() -> String {
    let raw = u32::from_be_bytes(uuid::Uuid::new_v4().as_bytes()[..4].try_into().unwrap());
    format!("{:08}", raw % 100_000_000)
}

#[derive(Default)]
pub struct PairingManager {
    active: Option<ActivePair>,
    access_password: Option<AccessPassword>,
    locked_until: Option<Instant>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairChallenge {
    pub code: String,
    pub expires_at_ms: i64,
}

impl PairingManager {
    pub fn start(&mut self, ttl: Duration) -> Result<PairChallenge, RpcError> {
        let now = Instant::now();
        if let Some(until) = self.locked_until {
            if now < until {
                return Err(RpcError::new(
                    ErrorCode::PairLocked,
                    "pairing is temporarily locked after repeated failures",
                ));
            }
            self.locked_until = None;
        }
        let ttl = ttl.clamp(Duration::from_secs(10), Duration::from_secs(600));
        let code = random_8_digit_code();
        let expires_at_ms = now_ms() + ttl.as_millis() as i64;
        self.active = Some(ActivePair {
            code: code.clone(),
            expires_at: now + ttl,
            expires_at_ms,
            attempts: 0,
        });
        Ok(PairChallenge {
            code,
            expires_at_ms,
        })
    }

    pub fn set_temp_password(&mut self, code: String) {
        self.access_password = Some(AccessPassword {
            mode: PasswordMode::Temp,
            value: code,
        });
    }

    pub fn refresh_temp_password(&mut self) -> String {
        let code = random_8_digit_code();
        self.set_temp_password(code.clone());
        code
    }

    pub fn set_fixed_password(&mut self, password: String) -> Result<(), RpcError> {
        let trimmed = password.trim();
        if trimmed.len() < 4 || trimmed.len() > 64 || trimmed.chars().any(char::is_control) {
            return Err(RpcError::new(
                ErrorCode::Internal,
                "password must be 4-64 printable characters",
            ));
        }
        self.access_password = Some(AccessPassword {
            mode: PasswordMode::Fixed,
            value: trimmed.to_owned(),
        });
        Ok(())
    }

    pub fn current_password(&self) -> Option<(PasswordMode, &str)> {
        self.access_password
            .as_ref()
            .map(|p| (p.mode, p.value.as_str()))
    }

    pub fn verify_and_consume(
        &mut self,
        ekm: &[u8; 32],
        host_pk: &[u8; 32],
        client_pk: &[u8; 32],
        proof: &[u8; 32],
    ) -> Result<(), RpcError> {
        let now = Instant::now();
        if let Some(until) = self.locked_until {
            if now < until {
                return Err(RpcError::new(ErrorCode::PairLocked, "pairing locked"));
            }
            self.locked_until = None;
        }
        // 1. Check one-time CLI pairing code (120s TTL, single-use).
        let had_active = self.active.is_some();
        if let Some(mut active) = self.active.take()
            && now < active.expires_at
        {
            if tls::verify_pair_proof(&active.code, ekm, host_pk, client_pk, proof) {
                return Ok(());
            }
            // Check persistent access password before counting as a failure.
            if let Some(ref pw) = self.access_password
                && tls::verify_pair_proof(&pw.value, ekm, host_pk, client_pk, proof)
            {
                self.active = Some(active);
                return Ok(());
            }
            active.attempts += 1;
            if active.attempts >= PAIR_MAX_ATTEMPTS {
                self.locked_until = Some(now + PAIR_COOLDOWN);
                return Err(RpcError::new(
                    ErrorCode::PairLocked,
                    "too many invalid pairing attempts; locked for 60s",
                ));
            }
            self.active = Some(active);
            return Err(RpcError::new(
                ErrorCode::Unauthorized,
                "invalid pairing code or password",
            ));
        }
        // 2. Check panel access password (temp or fixed, rate-limited).
        if let Some(ref pw) = self.access_password {
            if tls::verify_pair_proof(&pw.value, ekm, host_pk, client_pk, proof) {
                return Ok(());
            }
            // Reuse a lightweight attempt counter when no CLI challenge is active.
            let counter = self.active.get_or_insert_with(|| ActivePair {
                code: String::new(),
                expires_at: now + PAIR_COOLDOWN,
                expires_at_ms: now_ms() + PAIR_COOLDOWN.as_millis() as i64,
                attempts: 0,
            });
            counter.attempts += 1;
            if counter.attempts >= PAIR_MAX_ATTEMPTS {
                self.active = None;
                self.locked_until = Some(now + PAIR_COOLDOWN);
                return Err(RpcError::new(
                    ErrorCode::PairLocked,
                    "too many invalid password attempts; locked for 60s",
                ));
            }
            return Err(RpcError::new(ErrorCode::Unauthorized, "invalid password"));
        }
        Err(RpcError::new(
            ErrorCode::PairExpired,
            if had_active {
                "pairing code expired"
            } else {
                "no active pairing session"
            },
        ))
    }

    pub fn has_active(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|p| Instant::now() < p.expires_at)
    }

    pub fn ensure_ok_len(name: &str) -> Result<()> {
        ensure!(name.len() <= 128, "name too long");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_enforces_expiry_single_use_and_lockout() {
        let mut mgr = PairingManager::default();
        let ekm = [7u8; 32];
        let host = [8u8; 32];
        let client = [9u8; 32];

        // Single-use success.
        let ch = mgr.start(Duration::from_secs(120)).unwrap();
        let good_proof = tls::compute_pair_proof(&ch.code, &ekm, &host, &client);
        assert!(
            mgr.verify_and_consume(&ekm, &host, &client, &good_proof)
                .is_ok()
        );
        assert_eq!(
            mgr.verify_and_consume(&ekm, &host, &client, &good_proof)
                .unwrap_err()
                .code,
            ErrorCode::PairExpired as i32
        );

        // 5 failures trigger 60s lockout.
        let _ch = mgr.start(Duration::from_secs(120)).unwrap();
        let bad_proof = [0u8; 32];
        for i in 1..PAIR_MAX_ATTEMPTS {
            assert_eq!(
                mgr.verify_and_consume(&ekm, &host, &client, &bad_proof)
                    .unwrap_err()
                    .code,
                ErrorCode::Unauthorized as i32,
                "attempt {i}"
            );
        }
        assert_eq!(
            mgr.verify_and_consume(&ekm, &host, &client, &bad_proof)
                .unwrap_err()
                .code,
            ErrorCode::PairLocked as i32
        );
        assert_eq!(
            mgr.start(Duration::from_secs(120)).unwrap_err().code,
            ErrorCode::PairLocked as i32
        );
    }

    #[test]
    fn revoke_clears_authorized_pk_and_signals_active_connections() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = DeviceStore::load(dir.path()).unwrap();
        let pk = [42u8; 32];
        let rec = store.register(pk, "Laptop").unwrap();
        assert!(store.authorized_pks.read().unwrap().contains(&pk));
        let (_cid, rx) = store.register_connection(&rec.id);
        assert!(!*rx.borrow());
        assert!(store.revoke(&rec.id).unwrap());
        assert!(!store.authorized_pks.read().unwrap().contains(&pk));
        assert!(*rx.borrow());
        assert!(!store.revoke(&rec.id).unwrap());
    }

    #[test]
    fn access_password_supports_temp_fixed_refresh_and_lockout() {
        let mut mgr = PairingManager::default();
        let ekm = [3u8; 32];
        let host = [4u8; 32];
        let client = [5u8; 32];

        let temp = mgr.refresh_temp_password();
        let p_temp = tls::compute_pair_proof(&temp, &ekm, &host, &client);
        assert!(
            mgr.verify_and_consume(&ekm, &host, &client, &p_temp)
                .is_ok()
        );

        // Refresh invalidates old temp password.
        let temp2 = mgr.refresh_temp_password();
        assert_ne!(temp, temp2);
        assert_eq!(
            mgr.verify_and_consume(&ekm, &host, &client, &p_temp)
                .unwrap_err()
                .code,
            ErrorCode::Unauthorized as i32
        );
        let p_temp2 = tls::compute_pair_proof(&temp2, &ekm, &host, &client);
        assert!(
            mgr.verify_and_consume(&ekm, &host, &client, &p_temp2)
                .is_ok()
        );

        // Fixed password works repeatedly until locked by repeated failures.
        mgr.set_fixed_password("my-lan-pass".into()).unwrap();
        let p_fixed = tls::compute_pair_proof("my-lan-pass", &ekm, &host, &client);
        assert!(
            mgr.verify_and_consume(&ekm, &host, &client, &p_fixed)
                .is_ok()
        );
        assert!(
            mgr.verify_and_consume(&ekm, &host, &client, &p_fixed)
                .is_ok()
        );

        let bad = [1u8; 32];
        for _ in 0..(PAIR_MAX_ATTEMPTS - 1) {
            let _ = mgr.verify_and_consume(&ekm, &host, &client, &bad);
        }
        assert_eq!(
            mgr.verify_and_consume(&ekm, &host, &client, &bad)
                .unwrap_err()
                .code,
            ErrorCode::PairLocked as i32
        );
    }

    #[test]
    fn set_read_only_persists_and_kicks_active_connections() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = DeviceStore::load(dir.path()).unwrap();
        let rec = store.register([9u8; 32], "laptop").unwrap();
        assert!(!rec.read_only);
        let (_cid, rx) = store.register_connection(&rec.id);
        assert!(store.is_online(&rec.id));
        assert!(store.set_read_only(&rec.id, true).unwrap());
        assert!(*rx.borrow(), "tightening to read_only must kick live conn");
        assert!(store.is_read_only(&rec.id));
        assert!(!store.is_online(&rec.id));

        let reloaded = DeviceStore::load(dir.path()).unwrap();
        assert!(reloaded.is_read_only(&rec.id));
    }

    #[test]
    fn records_keep_the_current_name_address_and_disconnect_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = DeviceStore::load(dir.path()).unwrap();
        let id = store.register([7u8; 32], "clim-desktop").unwrap().id;
        let saved = || {
            let store = DeviceStore::load(dir.path()).unwrap();
            store.list()[0].clone()
        };

        store.touch(&id, Some("::ffff:10.0.0.5".parse().unwrap()));
        store.rename(&id, "  WORK-PC\n");
        assert_eq!(saved().name, "WORK-PC");
        assert_eq!(saved().last_ip.as_deref(), Some("10.0.0.5"));

        // 备注名不受电脑名更新和重新配对影响，留空恢复电脑名。
        assert!(store.set_alias(&id, " 书房\n电脑\u{202e} ").unwrap());
        store.rename(&id, "NEW-PC");
        store.register([7u8; 32], "NEWER-PC").unwrap();
        assert_eq!(saved().display_name(), "书房电脑");
        assert_eq!(saved().name, "NEWER-PC");
        assert!(store.set_alias(&id, "  ").unwrap());
        assert_eq!(saved().display_name(), "NEWER-PC");
        assert!(!store.set_alias("dev-none", "x").unwrap());

        // 还有别的连接时不算断开，最后一个断开才更新时间并保留地址。
        let (first, _rx1) = store.register_connection(&id);
        let (second, _rx2) = store.register_connection(&id);
        store.devices[0].last_seen_ms = 1;
        store.unregister_connection(&id, first);
        assert_eq!(store.list()[0].last_seen_ms, 1);
        store.unregister_connection(&id, second);
        assert!(saved().last_seen_ms > 1);
        assert_eq!(saved().last_ip.as_deref(), Some("10.0.0.5"));

        // 撤权后的收尾不会把设备写回来。
        let (conn, _rx) = store.register_connection(&id);
        assert!(store.revoke(&id).unwrap());
        store.unregister_connection(&id, conn);
        assert!(DeviceStore::load(dir.path()).unwrap().list().is_empty());
    }
}
