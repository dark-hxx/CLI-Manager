mod community;
mod sources;
use super::*;
use crate::plugins::{Action, Status};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Cursor, Write},
};
use zip::{ZipWriter, write::SimpleFileOptions};

const BASE: &str = "https://github.com/demo/store/releases/download";
const FOCUS: &str = "demo.test-1.0.0-universal.fdplug";

fn fixture(store: Store) -> Result<Host> {
    let mut host = Host::load(store)?;
    host.source = MarketSource {
        repository: "demo/store".into(),
        ..Default::default()
    };
    Ok(host)
}

fn signed(key: &SigningKey, value: Value) -> Vec<u8> {
    let raw = serde_json::to_vec(&value).unwrap();
    serde_json::to_vec(&json!({
        "payload": STANDARD.encode(&raw),
        "signature": STANDARD.encode(key.sign(&raw).to_bytes())
    }))
    .unwrap()
}

/// A data package: its manifest, the bytes that were signed, and the archive.
fn package_of(
    key: Option<&SigningKey>,
    id: &str,
    version: &str,
    kind: &str,
) -> Result<(Value, Vec<u8>, Vec<u8>)> {
    let data = b"{}";
    let m = json!({
        "id":id, "name":"demo", "version":version,
        "type":kind, "apiVersion":1, "target":"universal",
        "entry":"ui.json", "files":{"ui.json":format!("{:x}",Sha256::digest(data))}
    });
    let raw = serde_json::to_vec(&m)?;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("manifest.json", SimpleFileOptions::default())?;
    zip.write_all(&raw)?;
    if let Some(key) = key {
        zip.start_file("signature.json", SimpleFileOptions::default())?;
        zip.write_all(&serde_json::to_vec(
            &json!({"signature":STANDARD.encode(key.sign(&raw).to_bytes())}),
        )?)?;
    }
    zip.start_file("ui.json", SimpleFileOptions::default())?;
    zip.write_all(data)?;
    Ok((m, raw, zip.finish()?.into_inner()))
}

fn official_entry(m: &Value, package: &[u8]) -> Value {
    let name = |key: &str| m[key].as_str().unwrap_or_default();
    json!({
        "manifest":m, "tag":"plugins-12-1",
        "asset":format!("{}-{}-universal.fdplug", name("id"), name("version")),
        "size":package.len(), "sha256":format!("{:x}",Sha256::digest(package))
    })
}

fn directory(channel: &str, serial: u64, entries: Vec<Value>) -> Value {
    json!({"schema":3,"channel":channel,"serial":serial,"revoked":[],"entries":entries})
}

fn release(key: &SigningKey, sign: bool) -> Result<(Value, Vec<u8>)> {
    let (m, _, bytes) = package_of(sign.then_some(key), "demo.test", "1.0.0", "declarative")?;
    Ok((
        directory("official", 1, vec![official_entry(&m, &bytes)]),
        bytes,
    ))
}

fn offline(_: &str, _: usize, _: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    anyhow::bail!("unavailable")
}

#[test]
fn github_snapshot_download_offline_repair_and_withdrawal() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let key = SigningKey::from_bytes(&[43; 32]);
    let open = || fixture(Store::new(dir.path(), Some(key.verifying_key().to_bytes())));
    let mut h = open()?;
    let (mut idx, package) = release(&key, true)?;
    let raw = signed(&key, idx.clone());
    let catalog = h.sync_market(
        &|url, limit, _| {
            assert_eq!(url, format!("{BASE}/plugin-store-v3/index.json"));
            assert_eq!(limit, INDEX_LIMIT);
            Ok(raw.clone())
        },
        &|| true,
    )?;
    let c = &catalog.entries[0];
    assert!(!c.path.exists());
    let get = |url: &str, limit: usize, _: &dyn Fn() -> bool| {
        assert_eq!(url, format!("{BASE}/plugins-12-1/{FOCUS}"));
        assert_eq!(limit, package.len());
        Ok(package.clone())
    };
    assert!(h.download(c, &get, &|| false).is_err());
    assert!(
        h.download(c, &|_, _, _| Ok(vec![0; package.len()]), &|| true)
            .is_err()
    );
    assert!(!c.path.exists());
    drop(h.download(c, &get, &|| true)?);
    fs::write(&c.path, b"bad")?;
    assert!(h.download(c, &offline, &|| true).is_err());
    drop(h.download(c, &get, &|| true)?);
    let mut h = open()?;
    let restored = h.cached_market()?.expect("verified offline catalog");
    assert_eq!(restored.serial, Some(1));
    assert_eq!(restored.entries[0].manifest, c.manifest);
    let cached = h.sync_market(&offline, &|| true)?;
    assert!(!catalog.offline && cached.offline);
    assert_eq!(cached.warnings.len(), 1);
    let preview = h.download(&cached.entries[0], &offline, &|| true)?;
    assert_eq!(preview.source, c.source());
    assert!(!preview.source.contains("0.00 MiB"));
    h.apply(Action::Install, Some(preview), true)?;
    h.apply(Action::Enable(c.manifest.id.clone()), None, true)?;
    assert_eq!(h.items()[0].status, Status::Ready);
    idx["serial"] = json!(2);
    idx["revoked"] = json!([{"id":"demo.test","version":"1.0.0"}]);
    let revoked = signed(&key, idx.clone());
    assert!(
        h.sync_market(&|_, _, _| Ok(revoked.clone()), &|| true)?
            .entries
            .is_empty()
    );
    assert!(h.download(c, &get, &|| true).is_err());
    assert!(h.sync_market(&|_, _, _| Ok(raw.clone()), &|| true).is_err());
    idx["serial"] = json!(3);
    idx["revoked"] = json!([]);
    assert!(
        h.sync_market(&|_, _, _| Ok(signed(&key, idx.clone())), &|| true)
            .is_err()
    );
    let mut h = open()?;
    assert!(matches!(h.items()[0].status, Status::Blocked(_)));
    assert!(
        h.apply(Action::Enable(c.manifest.id.clone()), None, true)
            .is_err()
    );
    h.apply(Action::Uninstall(c.manifest.id.clone()), None, true)?;
    assert!(h.inspect(&c.path).is_err());
    assert!(h.scan(&catalog.directory)?.entries.is_empty());
    Ok(())
}

#[test]
fn reject_unsigned_packages_forged_duplicate_or_unsafe_catalog_and_cancellation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let key = SigningKey::from_bytes(&[44; 32]);
    let mut h = fixture(Store::new(dir.path(), Some(key.verifying_key().to_bytes())))?;
    let (mut index, bytes) = release(&key, false)?;
    assert!(
        h.sync_market(
            &|_, _, _| Ok(signed(&SigningKey::from_bytes(&[45; 32]), index.clone())),
            &|| true
        )
        .is_err()
    );
    assert!(
        h.sync_market(&|_, _, _| panic!("unexpected request"), &|| false)
            .is_err()
    );
    let result = h.sync_market(&|_, _, _| Ok(signed(&key, index.clone())), &|| true)?;
    let c = &result.entries[0];
    assert!(
        h.download(c, &|_, _, _| Ok(bytes.clone()), &|| true)
            .is_err()
    );
    assert!(!c.path.exists());
    index["serial"] = json!(2);
    for (field, value) in [
        ("asset", json!("../other")),
        ("size", json!(PACKAGE_LIMIT + 1)),
        ("tag", json!("main")),
        ("sha256", json!("invalid")),
    ] {
        let mut unsafe_index = index.clone();
        unsafe_index["entries"][0][field] = value;
        let found = h.load_market(
            h.source.clone(),
            Some(false),
            &|_, _, _| Ok(signed(&key, unsafe_index.clone())),
            &|| true,
        )?;
        assert!(found.entries.is_empty() && found.newer == 1, "{field}");
    }
    let duplicate = index["entries"][0].clone();
    index["entries"].as_array_mut().unwrap().push(duplicate);
    let found = h.sync_market(&|_, _, _| Ok(signed(&key, index.clone())), &|| true)?;
    assert_eq!((found.entries.len(), found.newer), (1, 0));
    assert_eq!(h.sync_market(&offline, &|| true)?.serial, Some(2));
    Ok(())
}

#[test]
fn missing_key_skips_network_and_only_verified_sync_repairs_damaged_cache() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut no_key = fixture(Store::new(dir.path(), None))?;
    assert!(
        no_key
            .sync_market(&|_, _, _| panic!("no network without a key"), &|| true)
            .is_err()
    );
    let key = SigningKey::from_bytes(&[46; 32]);
    let (idx, _) = release(&key, true)?;
    let bytes = signed(&key, idx);
    let open = || fixture(Store::new(dir.path(), Some(key.verifying_key().to_bytes())));
    let good = |_: &str, _: usize, _: &dyn Fn() -> bool| Ok(bytes.clone());
    let mut h = open()?;
    let cat = h.sync_market(&good, &|| true)?;
    let manifest = &cat.entries[0].manifest;
    let index = cat.directory.join("index-v3.json");
    // What an older app left behind was signed with another key. It is not ours to read.
    for old in ["index-v2.json", "index.json"] {
        fs::write(cat.directory.join(old), b"former")?;
    }
    assert_eq!(open()?.policy.serial, h.policy.serial);
    assert_eq!(fs::read(&index)?, bytes);
    fs::write(&index, b"damaged")?;
    let mut h = open()?;
    assert!(h.policy.allow(manifest).is_err());
    assert!(h.sync_market(&offline, &|| true).is_err());
    assert!(
        h.sync_market(&|_, _, _| Ok(b"forged".to_vec()), &|| true)
            .is_err()
    );
    assert_eq!(fs::read(&index)?, b"damaged");
    h.sync_market(&good, &|| true)?;
    open()?.policy.allow(manifest)?;
    assert_eq!(fs::read(index)?, bytes);
    Ok(())
}

#[test]
#[ignore = "requires the output of `store.py sign --demo` from the plugin repository"]
fn verify_publisher_output_with_desktop_loader() -> Result<()> {
    let base =
        std::path::PathBuf::from(std::env::var_os("PLUGIN_DEMO_DIR").context("PLUGIN_DEMO_DIR")?);
    let public = |name: &str| -> Result<Key> {
        crate::plugins::trust::parse_key(&fs::read_to_string(base.join(name))?)
    };
    let dir = tempfile::tempdir()?;
    let mut store = Store::new(dir.path(), Some(public("demo.pub")?));
    // Optional: a community directory from `scan.py sign`, with its packages beside it.
    let community = base.join("community.pub").exists();
    if community {
        store.community = Some(public("community.pub")?);
    }
    let mut h = fixture(store)?;
    let get = |url: &str, _: usize, _: &dyn Fn() -> bool| {
        let name = match url.rsplit('/').next().unwrap() {
            "index.json" if url.contains("community") => "community.json",
            name => name,
        };
        Ok(fs::read(base.join(name))?)
    };
    let catalog = h.sync_market(&get, &|| true)?;
    assert!(catalog.warnings.is_empty() && catalog.newer == 0 && !catalog.community_stale);
    assert!(catalog.entries.iter().any(|c| !c.community()));
    assert_eq!(community, catalog.entries.iter().any(Candidate::community));
    for c in catalog.latest() {
        let preview = h.download(c, &get, &|| true)?;
        h.apply(Action::Install, Some(preview), true)?;
        h.apply(Action::Enable(c.manifest.id.clone()), None, true)?;
        h.apply(Action::Uninstall(c.manifest.id.clone()), None, true)?;
    }
    Ok(())
}

#[test]
fn local_development_and_author_keys_never_authorize_market_downloads() -> Result<()> {
    use crate::plugins::trust::Change;
    let root = tempfile::tempdir()?;
    let key = SigningKey::from_bytes(&[51; 32]);
    let author = SigningKey::from_bytes(&[52; 32]);
    let mut h = fixture(Store::new(
        root.path(),
        Some(key.verifying_key().to_bytes()),
    ))?;
    h.apply(Action::Trust(Change::Developer(true)), None, true)?;
    h.apply(
        Action::Trust(Change::Add(author.verifying_key().to_bytes())),
        None,
        true,
    )?;
    let (index, package) = release(&author, true)?;
    let file = root.path().join("local.fdplug");
    fs::write(&file, &package)?;
    assert!(h.inspect(&file).is_ok());
    assert!(
        h.sync_market(&|_, _, _| Ok(signed(&author, index.clone())), &|| true)
            .is_err()
    );
    let catalog = h.sync_market(&|_, _, _| Ok(signed(&key, index.clone())), &|| true)?;
    assert!(
        h.download(&catalog.entries[0], &|_, _, _| Ok(package.clone()), &|| {
            true
        })
        .is_err()
    );
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "Downloads and verifies the public catalog and one package using the desktop network stack"]
fn live_market_download_through_desktop_transport() -> Result<()> {
    let key = crate::plugins::official_key()?;
    let root = tempfile::tempdir()?;
    let mut host = Host::load(Store::new(root.path(), Some(key)))?;
    let market = host.source.repository.clone();
    let proxy = crate::connections::MarketProxy::default();
    let get = |url: &str, limit: usize, current: &dyn Fn() -> bool| {
        crate::online::plugin_get(&market, &proxy, url, limit, current)
    };
    let catalog = host.sync_market(&get, &|| true)?;
    assert!(!catalog.offline);
    let candidate = catalog.latest().next().context("No compatible release")?;
    let preview = host.download(candidate, &get, &|| true)?;
    assert_eq!(*preview, candidate.manifest);
    println!("Verified {} {}", preview.id, preview.version);
    Ok(())
}
