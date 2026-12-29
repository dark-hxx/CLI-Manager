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
        };
        self.devices.push(rec.clone());
        self.authorized_pks
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(pk);
        self.save()?;
        Ok(rec)
    }

    pub fn touch(&mut self, device_id: &str) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.id == device_id) {
            d.last_seen_ms = now_ms();
        }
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
            }
        }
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

#[derive(Default)]
pub struct PairingManager {
    active: Option<ActivePair>,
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
        let raw = u32::from_be_bytes(uuid::Uuid::new_v4().as_bytes()[..4].try_into().unwrap());
        let code = format!("{:08}", raw % 100_000_000);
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
        let Some(mut active) = self.active.take() else {
            return Err(RpcError::new(
                ErrorCode::PairExpired,
                "no active pairing session",
            ));
        };
        if now >= active.expires_at {
            return Err(RpcError::new(
                ErrorCode::PairExpired,
                "pairing code expired",
            ));
        }
        if tls::verify_pair_proof(&active.code, ekm, host_pk, client_pk, proof) {
            // Single-use: already removed via self.active.take().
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
        Err(RpcError::new(
            ErrorCode::Unauthorized,
            "invalid pairing code",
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
}
