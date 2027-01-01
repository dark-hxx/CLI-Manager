use super::*;
use crate::plugins::{bundled, trust::Origin};

const COMMUNITY: &str =
    "https://github.com/demo/store/releases/download/plugin-community-v3/index.json";
const AUTHOR: &str =
    "https://github.com/Alice/nord/releases/download/v1.0/alice.nord-1.0.0-universal.fdplug";

struct Market {
    data: tempfile::TempDir,
    official: SigningKey,
    community: SigningKey,
}

impl Market {
    fn new(seed: u8) -> Result<Self> {
        Ok(Self {
            data: tempfile::tempdir()?,
            official: SigningKey::from_bytes(&[seed; 32]),
            community: SigningKey::from_bytes(&[seed + 1; 32]),
        })
    }

    fn open(&self) -> Result<Host> {
        let mut store = Store::new(
            self.data.path(),
            Some(self.official.verifying_key().to_bytes()),
        );
        store.community = Some(self.community.verifying_key().to_bytes());
        fixture(store)
    }

    /// An entry as the scanner writes it: the author's unsigned package, and our signature
    /// over the manifest inside it.
    fn listed(&self, id: &str, version: &str) -> Result<(Value, Vec<u8>)> {
        let (m, raw, bytes) = package_of(None, id, version, "resource")?;
        let mut entry = official_entry(&m, &bytes);
        entry["repository"] = json!("Alice/nord");
        entry["owner"] = json!(7);
        entry["tag"] = json!("v1.0");
        entry["signature"] = json!(STANDARD.encode(self.community.sign(&raw).to_bytes()));
        Ok((entry, bytes))
    }

    fn directories(
        &self,
        official: Value,
        community: Value,
    ) -> impl Fn(&str, usize, &dyn Fn() -> bool) -> Result<Vec<u8>> {
        let (one, two) = (
            signed(&self.official, official),
            signed(&self.community, community),
        );
        move |url, _, _| match url {
            COMMUNITY => Ok(two.clone()),
            _ if url == format!("{BASE}/plugin-store-v3/index.json") => Ok(one.clone()),
            _ => anyhow::bail!("unexpected {url}"),
        }
    }
}

fn ids(catalog: &Catalog) -> Vec<&str> {
    catalog.latest().map(|c| c.manifest.id.as_str()).collect()
}

#[test]
fn community_plugins_come_from_their_author_and_stay_verified_after_install() -> Result<()> {
    let market = Market::new(60)?;
    let mut h = market.open()?;
    let (official, _) = release(&market.official, true)?;
    let (entry, bytes) = market.listed("alice.nord", "1.0.0")?;
    let get = market.directories(
        official.clone(),
        directory("community", 1, vec![entry.clone()]),
    );
    let catalog = h.sync_market(&get, &|| true)?;
    // Official plugins come first, whatever their names.
    assert_eq!(ids(&catalog), ["demo.test", "alice.nord"]);
    assert!(!catalog.community_stale && catalog.newer == 0);
    let c = catalog.versions("alice.nord").next().unwrap();
    assert!(c.community() && c.author_repository() == Some("Alice/nord"));
    assert!(c.source().starts_with("Alice/nord · v1.0 ·"));
    assert!(!catalog.entries[0].community());

    let fetch = |url: &str, limit: usize, _: &dyn Fn() -> bool| {
        assert_eq!((url, limit), (AUTHOR, bytes.len()));
        Ok(bytes.clone())
    };
    assert!(
        h.download(c, &|_, _, _| Ok(vec![0; bytes.len()]), &|| true)
            .is_err()
    );
    let preview = h.download(c, &fetch, &|| true)?;
    assert_eq!(preview.origin, Origin::Community);
    h.apply(Action::Install, Some(preview), true)?;
    h.apply(Action::Enable("alice.nord".into()), None, true)?;

    let mut h = market.open()?;
    assert_eq!(h.items()[0].status, Status::Ready);
    assert_eq!(
        ids(&h.cached_market()?.unwrap()),
        ["demo.test", "alice.nord"]
    );
    let folder = h.store.root.join("installed/alice.nord/1.0.0");
    h.apply(Action::Disable("alice.nord".into()), None, true)?;
    let signature = fs::read(folder.join("signature.json"))?;
    let forged = json!({"signature":STANDARD.encode(market.official.sign(b"x").to_bytes())});
    fs::write(folder.join("signature.json"), forged.to_string())?;
    assert!(
        h.apply(Action::Enable("alice.nord".into()), None, true)
            .is_err()
    );
    fs::write(folder.join("signature.json"), signature)?;
    h.apply(Action::Enable("alice.nord".into()), None, true)?;

    // A withdrawal in one directory does not reach into the other.
    let mut withdrawn = directory("community", 2, vec![]);
    withdrawn["revoked"] = json!([{"id":"alice.nord","version":"1.0.0"}]);
    let get = market.directories(official, withdrawn);
    assert_eq!(ids(&h.sync_market(&get, &|| true)?), ["demo.test"]);
    let mut h = market.open()?;
    assert!(matches!(h.items()[0].status, Status::Blocked(_)));
    assert!(h.download(c, &fetch, &|| true).is_err());
    h.apply(Action::Uninstall("alice.nord".into()), None, true)?;
    assert!(!folder.exists());
    Ok(())
}

#[test]
fn trouble_with_the_community_directory_never_hides_official_plugins() -> Result<()> {
    let market = Market::new(62)?;
    let mut h = market.open()?;
    let (official, _) = release(&market.official, true)?;
    let (entry, _) = market.listed("alice.nord", "1.0.0")?;
    let good = directory("community", 5, vec![entry.clone()]);
    // Signed by the wrong key, for the wrong directory, or not there at all.
    let one = signed(&market.official, official.clone());
    for reply in [
        Some(signed(&market.official, good.clone())),
        Some(signed(
            &market.community,
            directory("official", 5, vec![entry.clone()]),
        )),
        None,
    ] {
        let get = |url: &str, _: usize, _: &dyn Fn() -> bool| {
            if url.contains("community") {
                reply.clone().context("unavailable")
            } else {
                Ok(one.clone())
            }
        };
        let catalog = h.sync_market(&get, &|| true)?;
        assert_eq!(ids(&catalog), ["demo.test"]);
        assert!(catalog.community_stale && !catalog.offline);
    }
    let get = market.directories(official.clone(), good);
    assert_eq!(h.sync_market(&get, &|| true)?.entries.len(), 2);
    // An older directory is refused, and the newer one stays.
    let old = market.directories(official, directory("community", 4, vec![]));
    let catalog = h.sync_market(&old, &|| true)?;
    assert!(catalog.community_stale && catalog.entries.len() == 2);
    assert_eq!(h.community.serial, 5);
    // Cancelling is not a failure to work around.
    let live = std::cell::Cell::new(true);
    let cancelled = h.sync_market(
        &|url: &str, limit, current: &dyn Fn() -> bool| {
            live.set(!url.contains("community"));
            get(url, limit, current)
        },
        &|| live.get(),
    );
    assert_eq!(cancelled.unwrap_err().to_string(), CANCELLED);
    Ok(())
}

#[test]
fn unreadable_entries_are_skipped_and_official_ids_are_protected() -> Result<()> {
    let market = Market::new(64)?;
    let mut h = market.open()?;
    let (mut official, _) = release(&market.official, true)?;
    let known = official["entries"][0].clone();
    let mut later = Vec::new();
    for change in ["field", "format", "capability", "system"] {
        let mut entry = known.clone();
        let m = &mut entry["manifest"];
        m["id"] = json!(format!("demo.{change}"));
        match change {
            "field" => m["contributes"] = json!({"widgets":[]}),
            "format" => m["type"] = json!("wasm"),
            "capability" => m["requires"] = json!(["ui.future.v9"]),
            _ => m["target"] = json!("linux-x64"),
        }
        entry["asset"] = json!(format!(
            "demo.{change}-1.0.0-{}.fdplug",
            entry["manifest"]["target"].as_str().unwrap()
        ));
        later.push(entry);
    }
    // Something else entirely, and new fields beside the ones we know.
    later.push(json!("future"));
    let mut extended = known.clone();
    extended["rating"] = json!(5);
    official["entries"] = json!([[extended].as_slice(), &later].concat());
    official["mirrors"] = json!([]);

    let theirs: Vec<Value> = [
        "demo.test",
        "demo.field",
        "cli-manager.themes",
        "alice.nord",
    ]
    .iter()
    .map(|id| Ok(market.listed(id, "9.0.0")?.0))
    .collect::<Result<_>>()?;
    let get = market.directories(official, directory("community", 1, theirs));
    let catalog = h.sync_market(&get, &|| true)?;
    assert_eq!(ids(&catalog), ["demo.test", "alice.nord"]);
    assert!(!catalog.versions("demo.test").next().unwrap().community());
    // The Linux package is for another system, not for a newer app.
    assert_eq!(catalog.newer, 4);
    assert!(catalog.warnings.is_empty());

    // An official entry can't point elsewhere, and a community one must say where and who.
    let (mut listed, _) = market.listed("alice.nord", "1.0.0")?;
    let mut pointing = known;
    pointing["repository"] = json!("mallory/x");
    let one = directory("official", 2, vec![pointing]);
    for (field, value) in [
        ("repository", json!("Alice/../x")),
        ("tag", json!("a/b")),
        ("signature", Value::Null),
    ] {
        let kept = std::mem::replace(&mut listed[field], value);
        let get = market.directories(one.clone(), directory("community", 2, vec![listed.clone()]));
        let fresh = Market {
            data: tempfile::tempdir()?,
            official: market.official.clone(),
            community: market.community.clone(),
        };
        let catalog = fresh.open()?.sync_market(&get, &|| true)?;
        assert!(catalog.entries.is_empty() && catalog.newer == 2, "{field}");
        listed[field] = kept;
    }
    Ok(())
}

#[test]
fn a_mirror_answers_when_the_release_is_out_of_reach() -> Result<()> {
    let market = Market::new(66)?;
    let mut h = market.open()?;
    let (official, _) = release(&market.official, true)?;
    let mut newer = official.clone();
    newer["serial"] = json!(2);
    let (one, two) = (
        signed(&market.official, official),
        signed(&market.official, newer),
    );
    let asked = std::cell::RefCell::new(Vec::new());
    let mirrors = |raw: Option<Vec<u8>>, cdn: Option<Vec<u8>>| {
        let asked = &asked;
        move |url: &str, _: usize, _: &dyn Fn() -> bool| {
            asked
                .borrow_mut()
                .push(url.split('/').nth(2).unwrap().to_owned());
            match url {
                "https://raw.githubusercontent.com/demo/store/dist/official/index.json" => {
                    raw.clone()
                }
                "https://cdn.jsdelivr.net/gh/demo/store@dist/official/index.json" => cdn.clone(),
                _ => None,
            }
            .context("unreachable")
        }
    };
    let catalog = h.sync_market(&mirrors(None, Some(two.clone())), &|| true)?;
    assert!(!catalog.offline && catalog.serial == Some(2));
    assert_eq!(
        asked.borrow()[..3],
        [
            "github.com",
            "raw.githubusercontent.com",
            "cdn.jsdelivr.net"
        ]
    );
    // A mirror that is behind, or damaged, is no better than none: keep what we have.
    let catalog = h.sync_market(&mirrors(Some(b"bad".to_vec()), Some(one)), &|| true)?;
    assert!(catalog.offline && catalog.serial == Some(2));
    // What the release itself says is final, even when a mirror would pass.
    let forged = h.sync_market(
        &|url: &str, _, _| {
            if url.starts_with(BASE) {
                Ok(b"bad".to_vec())
            } else {
                Ok(two.clone())
            }
        },
        &|| true,
    );
    assert!(forged.is_err());
    Ok(())
}

#[test]
fn the_bundled_themes_move_to_the_signed_release() -> Result<()> {
    let market = Market::new(68)?;
    let mut h = market.open()?;
    h.install_bundled()?;
    let id = "cli-manager.themes";
    assert!(bundled::includes(id));
    assert_eq!(h.items()[0].origin, Origin::UnsignedData);
    let before = h.items()[0].manifest.version.clone();
    let (m, _, bytes) = package_of(Some(&market.official), id, "9.0.0", "resource")?;
    let (other, _, _) = package_of(Some(&market.official), "demo.data", "2.0.0", "resource")?;
    let get = market.directories(
        directory(
            "official",
            1,
            vec![official_entry(&m, &bytes), official_entry(&other, &bytes)],
        ),
        directory("community", 1, vec![]),
    );
    // Any other unsigned package still has to be uninstalled first.
    let (_, _, unsigned) = package_of(None, "demo.data", "1.0.0", "resource")?;
    let file = market.data.path().join("local.fdplug");
    fs::write(&file, unsigned)?;
    let preview = h.inspect(&file)?;
    h.apply(Action::Install, Some(preview), true)?;

    let catalog = h.sync_market(&get, &|| true)?;
    let items = h.items();
    let find = |id: &str| items.iter().find(|it| it.manifest.id == id).unwrap();
    assert!(catalog.update_for(find("demo.data")).is_none());
    let update = catalog.update_for(find(id)).context("no update")?;
    let preview = h.download(update, &|_, _, _| Ok(bytes.clone()), &|| true)?;
    h.apply(Action::Install, Some(preview), true)?;
    let items = h.items();
    let item = items.iter().find(|it| it.manifest.id == id).unwrap();
    assert_eq!(item.origin, Origin::Official);
    assert!(item.enabled && item.previous.is_none());
    let folder = h.store.root.join("installed").join(id);
    assert!(folder.join("9.0.0").exists() && !folder.join(before).exists());
    // The copy in the app is older now and must not come back.
    h.install_bundled()?;
    assert!(h.items().iter().any(|it| it.manifest.version == "9.0.0"));
    Ok(())
}

/// The smallest header this system's loader check accepts, followed by `tail`.
fn stub_program(tail: &str) -> Vec<u8> {
    let mut program = vec![0u8; 128];
    if cfg!(windows) {
        program[..2].copy_from_slice(b"MZ");
        program[60] = 64;
        program[64..70].copy_from_slice(b"PE\0\0\x64\x86");
        program[86] = 2;
        program[88..90].copy_from_slice(&[0x0b, 0x02]);
    } else {
        let cpu = if cfg!(target_arch = "aarch64") {
            0x0c
        } else {
            0x07
        };
        program[..8].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe, cpu, 0, 0, 1]);
        program[12] = 2;
    }
    program.extend(tail.as_bytes());
    program
}

/// A native package. The program is a stub, so starting it always fails.
fn native_of(key: Option<&SigningKey>, id: &str, version: &str) -> Result<(Value, Vec<u8>)> {
    let target = crate::plugins::package::target();
    let entry = if cfg!(windows) {
        "bin/plugin.exe"
    } else {
        "bin/plugin"
    };
    let program = stub_program(version);
    let m = json!({
        "id":id, "name":"demo", "version":version, "type":"native", "apiVersion":1,
        "target":target, "entry":entry,
        "files":{entry:format!("{:x}",Sha256::digest(&program))},
        "requires":["host.context.v1","host.services.v1","remote.bridge.v1","remote.workspace.v1"]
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
    zip.start_file(entry, SimpleFileOptions::default())?;
    zip.write_all(&program)?;
    Ok((m, zip.finish()?.into_inner()))
}

fn manifest_bytes(package: &[u8]) -> Result<Vec<u8>> {
    let mut raw = Vec::new();
    let mut zip = zip::ZipArchive::new(Cursor::new(package))?;
    std::io::Read::read_to_end(&mut zip.by_name("manifest.json")?, &mut raw)?;
    Ok(raw)
}

#[test]
fn a_formerly_bundled_native_plugin_keeps_working_and_moves_to_the_signed_release() -> Result<()> {
    use crate::plugins::trust::Change;
    let market = Market::new(74)?;
    let mut h = market.open()?;
    let (known, unknown) = ("demo.remote", "demo.other");
    let (m, signed_package) = native_of(Some(&market.official), known, "2.0.0")?;
    let (other, other_package) = native_of(Some(&market.official), unknown, "2.0.0")?;
    let mut entries = vec![
        official_entry(&m, &signed_package),
        official_entry(&other, &other_package),
    ];
    for (entry, id) in entries.iter_mut().zip([known, unknown]) {
        let target = crate::plugins::package::target();
        entry["asset"] = json!(format!("{id}-2.0.0-{target}.fdplug"));
    }
    let get = market.directories(
        directory("official", 1, entries),
        directory("community", 1, vec![]),
    );

    // Both are unsigned; only one is a package the app used to carry.
    let (_, old) = native_of(None, known, "1.0.0")?;
    let (_, stranger) = native_of(None, unknown, "1.0.0")?;
    bundled::remember_past(&manifest_bytes(&old)?)?;
    let file = market.data.path().join("local.fdplug");
    fs::write(&file, &stranger)?;
    assert!(h.inspect(&file).is_err());
    h.apply(Action::Trust(Change::Developer(true)), None, true)?;
    for package in [&old, &stranger] {
        fs::write(&file, package)?;
        let preview = h.inspect(&file)?;
        h.apply(Action::Install, Some(preview), true)?;
    }
    // Enabling the known one starts it at once. Here that fails, and it stays enabled.
    assert!(h.apply(Action::Enable(known.into()), None, true).is_err());
    h.apply(Action::Enable(unknown.into()), None, true)?;
    let find = |h: &Host, id: &str| h.items().into_iter().find(|it| it.manifest.id == id);
    assert!(find(&h, known).is_some_and(|it| it.enabled && it.status != Status::Ready));
    assert!(find(&h, unknown).is_some_and(|it| it.status == Status::Ready));

    // Without developer mode only the known one survives, including after a restart.
    h.apply(Action::Trust(Change::Developer(false)), None, true)?;
    let mut h = market.open()?;
    assert!(find(&h, known).is_some_and(|it| it.status == Status::Ready));
    assert!(find(&h, unknown).is_some_and(|it| matches!(it.status, Status::Blocked(_))));
    h.start_enabled();
    assert!(find(&h, known).is_some_and(|it| it.status != Status::Ready));
    let saved = h.store.storage(known)?.join("devices.json");
    fs::write(&saved, "{}")?;

    let catalog = h.sync_market(&get, &|| true)?;
    assert!(
        catalog
            .update_for(&find(&h, unknown).context("missing")?)
            .is_none()
    );
    let item = find(&h, known).context("missing")?;
    let update = catalog.update_for(&item).context("no update")?;
    let preview = h.download(update, &|_, _, _| Ok(signed_package.clone()), &|| true)?;
    h.apply(Action::Install, Some(preview), true)?;
    let item = find(&h, known).context("missing")?;
    assert_eq!(item.origin, Origin::Official);
    assert!(item.enabled && item.previous.is_none() && saved.exists());
    assert_eq!(item.manifest.version, "2.0.0");
    // The signed release resumes with the app just the same.
    let mut h = market.open()?;
    assert!(find(&h, known).is_some_and(|it| it.status == Status::Ready));
    h.start_enabled();
    assert!(find(&h, known).is_some_and(|it| it.enabled && it.status != Status::Ready));
    Ok(())
}

#[test]
fn an_edited_copy_of_a_formerly_bundled_plugin_is_not_trusted() -> Result<()> {
    let market = Market::new(76)?;
    let mut h = market.open()?;
    let id = "demo.remote";
    let (_, old) = native_of(None, id, "1.0.0")?;
    bundled::remember_past(&manifest_bytes(&old)?)?;
    let file = market.data.path().join("local.fdplug");
    fs::write(&file, &old)?;
    let preview = h.inspect(&file)?;
    h.apply(Action::Install, Some(preview), true)?;

    // Same program and version, but the manifest asks for something else.
    let root = h.store.root.clone();
    let edit = |path: &std::path::Path, at: &str| -> Result<()> {
        let mut value: Value = serde_json::from_slice(&fs::read(path)?)?;
        *value.pointer_mut(at).context("path")? = json!("changed");
        Ok(fs::write(path, serde_json::to_vec(&value)?)?)
    };
    edit(
        &root.join("installed").join(id).join("1.0.0/manifest.json"),
        "/name",
    )?;
    edit(&root.join("registry.json"), "/records/0/manifest/name")?;
    let mut h = market.open()?;
    assert!(h.apply(Action::Enable(id.into()), None, true).is_err());
    assert!(h.items().iter().all(|it| !it.enabled));
    Ok(())
}

#[test]
fn a_plugin_signed_with_the_former_key_says_so_and_uninstalls_cleanly() -> Result<()> {
    let market = Market::new(70)?;
    let mut h = market.open()?;
    let (index, bytes) = release(&market.official, true)?;
    let get = market.directories(index, directory("community", 1, vec![]));
    let catalog = h.sync_market(&get, &|| true)?;
    let preview = h.download(&catalog.entries[0], &|_, _, _| Ok(bytes.clone()), &|| true)?;
    h.apply(Action::Install, Some(preview), true)?;

    let mut store = Store::new(
        market.data.path(),
        Some(SigningKey::from_bytes(&[72; 32]).verifying_key().to_bytes()),
    );
    store.retired = Some(market.official.verifying_key().to_bytes());
    fs::remove_file(catalog.directory.join("index-v3.json"))?;
    let mut h = fixture(store)?;
    let error = h
        .apply(Action::Enable("demo.test".into()), None, true)
        .unwrap_err();
    assert!(error.to_string().contains("旧签名"), "{error:#}");
    // It explains and cleans up. It never lets a package in.
    let file = market.data.path().join("former.fdplug");
    fs::write(&file, &bytes)?;
    assert!(h.inspect(&file).is_err());
    h.apply(Action::Uninstall("demo.test".into()), None, true)?;
    assert!(!h.store.root.join("installed/demo.test").exists());
    Ok(())
}
