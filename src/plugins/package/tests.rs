#[test]
fn declared_screenshot_is_digest_checked_before_decoding() -> Result<()> {
    let mut m = manifest(Kind::Declarative, "index.json", b"{}");
    m.meta.screenshot = "preview.png".to_owned();
    assert!(validate(&m).is_err());
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([9, 8, 7, 255]))
        .write_to(&mut out, image::ImageFormat::Png)?;
    let image = out.into_inner();
    m.files.insert(
        m.meta.screenshot.clone(),
        format!("{:x}", Sha256::digest(&image)),
    );
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("example.fdplug");
    let raw = serde_json::to_vec(&m)?;
    archive(
        &path,
        &[
            (MANIFEST, &raw),
            ("index.json", b"{}"),
            ("preview.png", &image),
        ],
    )?;
    let bgra = details::screenshot(&m, Some(&path))?;
    assert_eq!(bgra.get_pixel(0, 0).0, [7, 8, 9, 255]);
    archive(
        &path,
        &[
            (MANIFEST, &raw),
            ("index.json", b"{}"),
            ("preview.png", b"modified"),
        ],
    )?;
    assert!(details::screenshot(&m, Some(&path)).is_err());
    Ok(())
}

use super::*;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;
use std::io::Write;
use zip::{ZipWriter, write::SimpleFileOptions};

#[test]
fn the_former_official_key_matches_what_was_published() -> Result<()> {
    // Public Tap Code 0.10.0 Windows manifest, preserved byte-for-byte across checkouts.
    let proof: serde_json::Value = serde_json::from_str(include_str!("tests/official.json"))?;
    let mut raw = STANDARD.decode(proof["payload"].as_str().unwrap())?;
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join(SIGNATURE),
        serde_json::to_vec(&json!({"signature": proof["signature"]}))?,
    )?;
    // The key it was signed with has since been replaced; only the constant remembers it.
    let key = crate::plugins::trust::parse_key(crate::plugins::trust::RETIRED_OFFICIAL)?;
    let trust = Trust {
        official: Some(&key),
        ..Default::default()
    };
    assert_eq!(
        check_signature(dir.path(), &raw, Kind::Native, trust)?,
        Origin::Official
    );
    raw.push(b' ');
    assert!(check_signature(dir.path(), &raw, Kind::Native, trust).is_err());
    Ok(())
}

fn unpack(path: &Path, dir: &Path, official: Option<&Key>) -> Result<Manifest> {
    super::unpack(
        path,
        dir,
        Trust {
            official,
            ..Default::default()
        },
        None,
    )
    .map(|v| v.0)
}

fn verify(dir: &Path, official: Option<&Key>) -> Result<Manifest> {
    super::verify(
        dir,
        Trust {
            official,
            ..Default::default()
        },
    )
    .map(|v| v.0)
}

fn manifest(kind: Kind, entry: &str, bytes: &[u8]) -> Manifest {
    Manifest {
        id: "sample.metrics".into(),
        version: "1.0.0".into(),
        name: "指标".into(),
        description: String::new(),
        kind,
        target: if kind == Kind::Native {
            target()
        } else {
            "universal"
        }
        .into(),
        api_version: 1,
        entry: entry.into(),
        meta: Default::default(),
        contributes: Default::default(),
        permissions: vec![],
        requires: vec![],
        optional: vec![],
        files: BTreeMap::from([(entry.to_string(), format!("{:x}", Sha256::digest(bytes)))]),
    }
}

fn archive(path: &Path, items: &[(&str, &[u8])]) -> Result<()> {
    let mut zip = ZipWriter::new(File::create(path)?);
    for &(name, content) in items {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(content)?;
    }
    zip.finish()?;
    Ok(())
}

#[test]
fn local_json_packages_verify_before_and_after_install() -> Result<()> {
    for kind in [Kind::Resource, Kind::Declarative] {
        let root = tempfile::tempdir()?;
        let output = tempfile::tempdir_in(root.path())?;
        let path = root.path().join("离线 安装.fdplug");
        let bytes = br#"{"value":true}"#;
        let m = manifest(kind, "assets/config.json", bytes);
        archive(
            &path,
            &[(MANIFEST, &serde_json::to_vec(&m)?), (&m.entry, bytes)],
        )?;
        let dir = output.path();
        assert_eq!(unpack(&path, dir, None)?, m);
        assert_eq!(verify(dir, None)?, m);
        assert!(unpack(&path, dir, None).is_err());
        fs::write(dir.join("sidecar.dll"), b"not declared")?;
        assert!(verify(dir, None).is_err());
        fs::remove_file(dir.join("sidecar.dll"))?;
        fs::create_dir(dir.join("extra"))?;
        assert!(verify(dir, None).is_err());
        fs::remove_dir(dir.join("extra"))?;
        let data = dir.join(&m.entry);
        let other = root.path().join("alias");
        fs::hard_link(&data, &other)?;
        assert!(verify(dir, None).is_err());
        fs::remove_file(other)?;
        fs::write(&data, b"{}")?;
        assert!(verify(dir, None).is_err());
        fs::remove_file(data)?;
        assert!(verify(dir, None).is_err());
    }
    Ok(())
}

#[test]
fn reject_manifest_ambiguity_and_unsupported_features() -> Result<()> {
    for id in [
        "",
        "sample",
        ".sample",
        "example.",
        "sample.a..b",
        "sample/other",
        "evil.COM5",
        "Nul.test",
        "a.con",
        "-scope.tool",
        "abc.def:2",
    ] {
        assert!(validate_id(id).is_err(), "{id}");
    }
    let m = manifest(Kind::Resource, "theme.json", b"{}");
    let mut raw = serde_json::to_value(&m)?;
    for (field, value) in [
        ("apiVersion", json!(2)),
        ("target", json!("unknown")),
        ("name", json!("spoof\u{202e}txt")),
        ("permissions", json!(["readKeys"])),
        ("version", json!("1.2")),
        ("entry", json!("other.json")),
        ("meta", json!({"repository":"file:///invalid"})),
        (
            "meta",
            json!({"issues":"https://github.com.bad.example/a/b"}),
        ),
        ("meta", json!({"minHost":"999.0.0"})),
        ("unknown", json!(true)),
    ] {
        let old = raw[field].take();
        raw[field] = value;
        if let Ok(candidate) = serde_json::from_value::<Manifest>(raw.clone()) {
            assert!(validate(&candidate).is_err(), "{field}");
        }
        raw[field] = old;
    }
    let encoded =
        serde_json::to_string(&m)?.replace("\"files\":{", "\"files\":{\"theme.json\":\"abc\",");
    assert!(serde_json::from_str::<Manifest>(&encoded).is_err());
    let mut m = m;
    for extra in [
        "theme.JSON",
        "theme.json/data",
        "MANIFEST.JSON",
        "signature.json",
        "MANIFEST.JSON/payload.json",
        "../escape.json",
    ] {
        m.files.insert(extra.to_owned(), "0".repeat(64));
        assert!(validate(&m).is_err(), "{extra}");
        m.files.remove(extra);
    }
    Ok(())
}

#[test]
fn reject_cross_platform_aliases_links_and_oversized_headers_before_writing() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("invalid.fdplug");
    let dest = tempfile::tempdir_in(root.path())?;
    fs::write(&path, b"bad data")?;
    assert!(
        unpack(&path, dest.path(), None)
            .unwrap_err()
            .to_string()
            .contains("Incomplete plugin package")
    );
    for name in [
        "../escape",
        "/escape",
        "a//b",
        "./file",
        "folder/..",
        "C:/abs",
        r"a\b",
        "x/COM3.txt",
        "x/aux",
        "x/dir.",
        "data:alt",
        "A/B ",
        "Manifest.Json",
    ] {
        archive(&path, &[(MANIFEST, b"{}"), (name, b"{}")])?;
        assert!(unpack(&path, dest.path(), None).is_err(), "{name}");
        assert!(fs::read_dir(dest.path())?.next().is_none(), "{name}");
    }
    let mut writer = ZipWriter::new(File::create(&path)?);
    writer.start_file(MANIFEST, SimpleFileOptions::default())?;
    writer.write_all(b"{}")?;
    writer.add_symlink("assets/link", "../outside", SimpleFileOptions::default())?;
    writer.finish()?;
    assert!(unpack(&path, dest.path(), None).is_err());
    archive(
        &path,
        &[(MANIFEST, &vec![b'x'; 256 * 1024 + 1]), ("a", b"{}")],
    )?;
    assert!(unpack(&path, dest.path(), None).is_err());
    assert!(fs::read_dir(dest.path())?.next().is_none());
    Ok(())
}

#[test]
fn duplicate_zip_entries_are_not_silently_merged() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("duplicate.fdplug");
    archive(&path, &[(MANIFEST, b"{}"), ("manifesz.json", b"{}")])?;
    // ZipWriter 本身不接受重名。合成两份同名清单，同时更新本地文件头和中央目录。
    let mut bytes = fs::read(&path)?;
    let mut changed = 0;
    for chunk in bytes
        .windows(MANIFEST.len())
        .enumerate()
        .filter_map(|(i, b)| (b == b"manifesz.json").then_some(i))
        .collect::<Vec<_>>()
    {
        bytes[chunk + 7] = b't';
        changed += 1;
    }
    assert_eq!(changed, 2);
    fs::write(&path, bytes)?;
    let dest = tempfile::tempdir_in(root.path())?;
    assert!(unpack(&path, dest.path(), None).is_err());
    assert!(fs::read_dir(dest.path())?.next().is_none());
    Ok(())
}

#[test]
fn non_native_entries_must_be_json_objects() -> Result<()> {
    let root = tempfile::tempdir()?;
    let file = root.path().join("invalid.fdplug");
    for bytes in [b"[]" as &[u8], b"not-json"] {
        let dest = tempfile::tempdir_in(root.path())?;
        let m = manifest(Kind::Declarative, "data.json", bytes);
        archive(
            &file,
            &[(MANIFEST, &serde_json::to_vec(&m)?), (&m.entry, bytes)],
        )?;
        assert!(unpack(&file, dest.path(), None).is_err());
    }
    Ok(())
}

#[test]
fn native_needs_trusted_raw_manifest_and_intact_platform_executable() -> Result<()> {
    #[cfg(windows)]
    let (entry, bytes) = (
        "bin/test.exe",
        fs::read(
            Path::new(&std::env::var_os("SystemRoot").context("SystemRoot")?)
                .join("System32/where.exe"),
        )?,
    );
    #[cfg(target_os = "macos")]
    let (entry, bytes) = ("bin/test", fs::read("/usr/bin/true")?);
    let m = manifest(Kind::Native, entry, &bytes);
    let raw = serde_json::to_vec(&m)?;
    let key = SigningKey::from_bytes(&[31; 32]);
    let public = key.verifying_key().to_bytes();
    let proof =
        serde_json::to_vec(&json!({"signature":STANDARD.encode(key.sign(&raw).to_bytes())}))?;
    let root = tempfile::tempdir()?;
    let path = root.path().join("signed.fdplug");
    archive(&path, &[(MANIFEST, &raw), (entry, &bytes)])?;
    let attempt = |key: Option<&[u8; 32]>| -> Result<()> {
        let dir = tempfile::tempdir_in(root.path())?;
        assert!(unpack(&path, dir.path(), key).is_err());
        Ok(())
    };
    attempt(Some(&public))?;
    archive(
        &path,
        &[(MANIFEST, &raw), (entry, &bytes), (SIGNATURE, &proof)],
    )?;
    attempt(None)?;
    attempt(Some(
        &SigningKey::from_bytes(&[32; 32]).verifying_key().to_bytes(),
    ))?;
    let dir = tempfile::tempdir_in(root.path())?;
    assert_eq!(unpack(&path, dir.path(), Some(&public))?, m);
    assert_eq!(verify(dir.path(), Some(&public))?, m);
    fs::write(dir.path().join(MANIFEST), serde_json::to_vec_pretty(&m)?)?;
    assert!(verify(dir.path(), Some(&public)).is_err());
    fs::write(dir.path().join(MANIFEST), &raw)?;
    fs::write(dir.path().join(entry), b"changed")?;
    assert!(verify(dir.path(), Some(&public)).is_err());
    let fake = b"not a native executable";
    let bad = serde_json::to_vec(&manifest(Kind::Native, entry, fake))?;
    let proof =
        serde_json::to_vec(&json!({"signature":STANDARD.encode(key.sign(&bad).to_bytes())}))?;
    archive(
        &path,
        &[(MANIFEST, &bad), (entry, fake), (SIGNATURE, &proof)],
    )?;
    attempt(Some(&public))?;
    Ok(())
}

#[test]
fn developer_mode_accepts_only_missing_signatures_and_pins_installed_origins() -> Result<()> {
    use crate::plugins::{Action, Status, host::Host, registry::Store, trust::Change};
    #[cfg(windows)]
    let (entry, bytes) = (
        "bin/test.exe",
        fs::read(
            Path::new(&std::env::var_os("SystemRoot").context("SystemRoot")?)
                .join("System32/where.exe"),
        )?,
    );
    #[cfg(target_os = "macos")]
    let (entry, bytes) = ("bin/test", fs::read("/usr/bin/true")?);
    let mut m = manifest(Kind::Native, entry, &bytes);
    let id = m.id.clone();
    let raw = serde_json::to_vec(&m)?;
    let root = tempfile::tempdir()?;
    let path = root.path().join("example.fdplug");
    let open = || Host::load(Store::new(root.path(), None));
    let mut h = open()?;
    let dev = |on| Action::Trust(Change::Developer(on));
    archive(&path, &[(MANIFEST, &raw), (entry, &bytes)])?;
    assert!(h.inspect(&path).is_err());
    assert!(h.apply(dev(true), None, false).is_err());
    assert!(h.scan(root.path())?.entries.is_empty());
    h.apply(dev(true), None, true)?;
    let mut h = open()?;
    let catalog = h.scan(root.path())?;
    let staged = h.inspect_candidate(&catalog.entries[0])?;
    assert_eq!(staged.origin, Origin::Developer);
    h.apply(dev(false), None, true)?;
    assert!(h.apply(Action::Install, Some(staged), true).is_err());
    h.apply(dev(true), None, true)?;
    let staged = h.inspect(&path)?;
    h.apply(Action::Install, Some(staged), true)?;
    h.apply(Action::Enable(id.clone()), None, true)?;
    m.version = "1.1.0".into();
    let update = serde_json::to_vec(&m)?;
    archive(&path, &[(MANIFEST, &update), (entry, &bytes)])?;
    let staged = h.inspect(&path)?;
    h.apply(Action::Install, Some(staged), true)?;
    h.apply(Action::Enable(id.clone()), None, true)?;
    h.apply(dev(false), None, true)?;
    let mut h = open()?;
    assert!(matches!(h.items()[0].status, Status::Blocked(_)));
    assert!(h.apply(Action::Enable(id.clone()), None, true).is_err());
    assert!(h.apply(Action::Rollback(id.clone()), None, true).is_err());
    h.apply(dev(true), None, true)?;
    assert_eq!(h.items()[0].status, Status::Disabled);
    h.apply(Action::Rollback(id.clone()), None, true)?;
    h.apply(Action::Uninstall(id.clone()), None, true)?;
    let key = SigningKey::from_bytes(&[43; 32]);
    let public = key.verifying_key().to_bytes();
    let proof =
        serde_json::to_vec(&json!({"signature":STANDARD.encode(key.sign(&raw).to_bytes())}))?;
    archive(
        &path,
        &[(MANIFEST, &raw), (entry, &bytes), (SIGNATURE, &proof)],
    )?;
    assert!(h.inspect(&path).is_err());
    h.apply(Action::Trust(Change::Add(public)), None, true)?;
    let staged = h.inspect(&path)?;
    assert_eq!(staged.origin, Origin::User(public));
    h.apply(Action::Install, Some(staged), true)?;
    archive(
        &path,
        &[(MANIFEST, &update), (entry, &bytes), (SIGNATURE, &proof)],
    )?;
    assert!(h.inspect(&path).is_err());
    archive(&path, &[(MANIFEST, &update), (entry, &bytes)])?;
    assert!(h.inspect(&path).is_err());
    let file = root
        .path()
        .join("plugins/installed")
        .join(&id)
        .join("1.0.0/signature.json");
    fs::remove_file(&file)?;
    assert!(h.apply(Action::Enable(id.clone()), None, true).is_err());
    fs::write(file, &proof)?;
    h.apply(Action::Enable(id.clone()), None, true)?;
    h.apply(Action::Trust(Change::Remove(public)), None, true)?;
    h.apply(Action::Uninstall(id.clone()), None, true)?;
    assert!(!root.path().join("plugins/installed").join(&id).exists());
    Ok(())
}

#[test]
fn compatibility_checks_features_even_at_the_same_version() -> Result<()> {
    let mut m = manifest(
        Kind::Native,
        if cfg!(windows) { "bin/a.exe" } else { "bin/a" },
        b"binary",
    );
    let version = env!("CARGO_PKG_VERSION").to_owned();
    m.meta.min_host = version.clone();
    m.meta.max_host = version;
    m.requires = vec!["host.context.v1".into(), "agent.activity.v1".into()];
    m.optional = vec!["future.menu.v2".into()];
    assert!(validate(&m).is_err());
    m.permissions = vec!["agent.activity".into()];
    validate(&m)?;
    assert!(m.needs_grant(false) && !m.needs_grant(true));
    let context = m.context(false, None)?;
    assert_eq!(context["unavailable"], json!(["future.menu.v2"]));
    assert_eq!(context["granted"], json!([]));
    assert_eq!(m.context(true, None)?["granted"], json!(["agent.activity"]));
    m.requires.push(m.optional.pop().unwrap());
    assert!(
        validate(&m)
            .unwrap_err()
            .to_string()
            .contains("future.menu.v2")
    );
    validate_stored(&m)?;
    m.requires.pop();
    m.optional.push("agent.activity.v1".into());
    assert!(validate(&m).is_err());
    m.optional.clear();
    m.meta.min_host.clear();
    m.meta.max_host = "0.0.1".into();
    assert!(validate(&m).is_err());
    Ok(())
}

#[test]
fn localization_is_bounded_and_cannot_relabel_permissions() -> Result<()> {
    let mut m = manifest(Kind::Declarative, "index.json", b"{}");
    m.contributes = serde_json::from_value(
        json!({"commands":[{"id":"hello","title":"Hello","action":{"notify":"Hello!"}}]}),
    )?;
    m.meta.locales = serde_json::from_value(json!({"zh-CN":{"notify.hello":"您好"}}))?;
    validate(&m)?;
    use crate::model::Language::{Chinese, English};
    assert_eq!(m.localized(Chinese, "notify.hello", "Hello!"), "您好");
    assert_eq!(m.localized(English, "notify.hello", "Hello!"), "Hello!");
    assert!(
        serde_json::from_str::<crate::plugins::presentation::Locales>(
            r#"{"en-US":{"name":"a","name":"b"}}"#
        )
        .is_err()
    );
    m.meta.icon = "../bad.svg".into();
    assert!(validate(&m).is_err());
    m.meta.icon.clear();
    for labels in [
        json!({"setting.host.agentActivity":"safe"}),
        json!({"notify.hello":"x".repeat(361)}),
        json!({"command.bogus":"foo"}),
        json!({"name":"a\nb"}),
    ] {
        m.meta.locales = serde_json::from_value(json!({"zh-CN":labels}))?;
        assert!(validate(&m).is_err());
    }
    Ok(())
}

#[test]
fn presentation_is_opt_in_and_uses_host_tokens() -> Result<()> {
    use crate::plugins::presentation::Presentation;
    let mut m = manifest(
        Kind::Native,
        if cfg!(windows) { "bin/a.exe" } else { "bin/a" },
        b"binary",
    );
    let ui = Presentation {
        lang: crate::model::Language::English,
        theme: crate::style::Theme::new(false),
        font: "Example".into(),
        size: 15,
    };
    assert!(m.context(false, Some(&ui))?.get("presentation").is_none());
    m.optional.push("ui.presentation.v1".into());
    assert!(validate(&m).is_err());
    m.requires.push("host.context.v1".into());
    validate(&m)?;
    let ctx = m.context(false, Some(&ui))?;
    let tokens = &ctx["presentation"];
    assert_eq!(tokens["locale"], "en-US");
    assert_eq!(tokens["fontSize"], 15);
    assert_eq!(
        tokens["colors"]["accent"],
        format!("#{:06x}", ui.theme.accent)
    );
    Ok(())
}
