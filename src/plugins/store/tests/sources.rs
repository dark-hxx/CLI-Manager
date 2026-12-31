use super::*;
use crate::plugins::trust::Change;

#[test]
fn switch_requires_online_verification_and_persists_without_crossing_caches() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let key = SigningKey::from_bytes(&[47; 32]);
    let open = || Host::load(Store::new(dir.path(), Some(key.verifying_key().to_bytes())));
    let mut host = open()?;
    host.source = MarketSource {
        repository: "demo/first".into(),
        ..Default::default()
    };
    let (idx, bytes) = release(&key, true)?;
    let raw = signed(&key, idx.clone());
    let online = |_: &str, _: usize, _: &dyn Fn() -> bool| Ok(raw.clone());
    let original = host.sync_market(&online, &|| true)?;
    let other = MarketSource::custom("https://github.com/demo/second.git", "")?;
    let choice = dir.path().join("plugins/marketplace.json");
    host.load_market(other.clone(), Some(false), &online, &|| true)?;
    assert!(!choice.exists());
    assert_eq!(host.source.repository, "demo/first");
    assert!(
        host.load_market(other.clone(), Some(true), &offline, &|| true)
            .is_err()
    );
    let cancel = std::cell::Cell::new(false);
    assert!(
        host.load_market(
            other.clone(),
            Some(true),
            &|_, _, _| {
                cancel.set(true);
                Ok(raw.clone())
            },
            &|| !cancel.get()
        )
        .is_err()
    );
    assert!(!choice.exists());
    let next = host.load_market(
        other.clone(),
        Some(true),
        &|url, _, _| {
            assert_eq!(
                url,
                "https://github.com/demo/second/releases/download/plugin-store-v3/index.json"
            );
            Ok(raw.clone())
        },
        &|| true,
    )?;
    assert_ne!(original.directory, next.directory);
    assert!(
        host.download(&original.entries[0], &online, &|| true)
            .is_err()
    );
    let mut reopened = open()?;
    assert_eq!(reopened.source, other);
    let c = reopened.cached_market()?.unwrap().entries.remove(0);
    assert!(c.source().starts_with("demo/second ·"));
    reopened.download(
        &c,
        &|url, _, _| {
            assert!(
                url.starts_with("https://github.com/demo/second/releases/download/plugins-12-1/")
            );
            Ok(bytes.clone())
        },
        &|| true,
    )?;
    assert!(!original.entries[0].path.exists());
    assert!(reopened.sync_market(&offline, &|| true)?.offline);
    assert!(
        reopened
            .load_market(other.clone(), Some(false), &offline, &|| true)
            .is_err()
    );
    let third = MarketSource::custom("demo/third", "")?;
    assert!(
        reopened
            .load_market(third, Some(true), &|_, _, _| Ok(b"bad".to_vec()), &|| true)
            .is_err()
    );
    assert_eq!(open()?.source, other);
    let mut revoked = idx;
    revoked["serial"] = json!(2);
    revoked["revoked"] = json!([{"id":"demo.test","version":"1.0.0"}]);
    reopened.sync_market(&|_, _, _| Ok(signed(&key, revoked.clone())), &|| true)?;
    let mut reopened = open()?;
    let first = MarketSource {
        repository: "demo/first".into(),
        ..Default::default()
    };
    assert!(
        reopened
            .load_market(first.clone(), Some(true), &online, &|| true)
            .is_err()
    );
    assert_eq!(open()?.source, other);
    reopened.load_market(
        first,
        Some(true),
        &|_, _, _| Ok(signed(&key, revoked.clone())),
        &|| true,
    )?;
    assert!(!open()?.source.custom);
    Ok(())
}

#[test]
fn custom_signer_requires_explicit_trust_and_cannot_replace_other_signers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let official = SigningKey::from_bytes(&[48; 32]);
    let author = SigningKey::from_bytes(&[49; 32]);
    let key = author.verifying_key().to_bytes();
    let source = MarketSource::custom("demo/author", &STANDARD.encode(key))?;
    let open = || {
        Host::load(Store::new(
            dir.path(),
            Some(official.verifying_key().to_bytes()),
        ))
    };
    let mut host = open()?;
    host.source = MarketSource {
        repository: "demo/store".into(),
        ..Default::default()
    };
    let (idx, bytes) = release(&author, true)?;
    let online = |_: &str, _: usize, _: &dyn Fn() -> bool| Ok(signed(&author, idx.clone()));
    assert!(
        host.load_market(
            source.clone(),
            Some(true),
            &|_, _, _| panic!("untrusted"),
            &|| true
        )
        .is_err()
    );
    host.apply(Action::Trust(Change::Add(key)), None, true)?;
    let catalog = host.load_market(source.clone(), Some(true), &online, &|| true)?;
    let preview = host.download(&catalog.entries[0], &|_, _, _| Ok(bytes.clone()), &|| true)?;
    assert_eq!(preview.origin, Origin::User(key));
    host.apply(Action::Install, Some(preview), true)?;
    host.apply(Action::Enable("demo.test".into()), None, true)?;
    let (index, official_bytes) = release(&official, true)?;
    let mirror = MarketSource::custom("demo/official", "")?;
    let catalog = host.load_market(
        mirror,
        Some(true),
        &|_, _, _| Ok(signed(&official, index.clone())),
        &|| true,
    )?;
    assert!(!catalog.entries[0].same_source(&host.items()[0]));
    assert_eq!(host.items()[0].status, Status::Ready);
    let preview = host.download(
        &catalog.entries[0],
        &|_, _, _| Ok(official_bytes.clone()),
        &|| true,
    )?;
    assert!(host.apply(Action::Install, Some(preview), true).is_err());
    let mut host = open()?;
    assert_eq!(host.items()[0].status, Status::Ready);
    let mut revoked = idx.clone();
    revoked["serial"] = json!(2);
    revoked["revoked"] = json!([{"id":"demo.test","version":"1.0.0"}]);
    host.load_market(
        source.clone(),
        Some(true),
        &|_, _, _| Ok(signed(&author, revoked.clone())),
        &|| true,
    )?;
    assert!(matches!(open()?.items()[0].status, Status::Blocked(_)));
    assert!(host.sync_market(&online, &|| true).is_err());
    host.apply(Action::Trust(Change::Remove(key)), None, true)?;
    assert!(
        host.load_market(source, Some(true), &|_, _, _| panic!("removed"), &|| true)
            .is_err()
    );
    Ok(())
}

#[test]
fn source_validation_rejects_url_tricks_and_unverified_defaults() -> Result<()> {
    for valid in [
        "demo/store",
        "https://github.com/demo/store/",
        "https://github.com/demo/store.git",
    ] {
        assert_eq!(MarketSource::custom(valid, "")?.repository, "demo/store");
    }
    for invalid in [
        "",
        "http://github.com/demo/store",
        "https://github.com:443/demo/store",
        "https://github.com.evil.org/demo/store",
        "https://user@github.com/demo/store",
        "demo/..",
        "demo//store",
        "demo/store.git.git",
        "demo/store?x",
        "demo/s%2ft",
        "demo/store#token",
        "demo/store\\file",
    ] {
        assert!(MarketSource::custom(invalid, "").is_err(), "{invalid}");
    }
    let key = SigningKey::from_bytes(&[54; 32]);
    let cfg = json!({"repository":"demo/signed","provider":"github","channel":"plugin-store-v3"});
    let signed = signed(&key, cfg);
    let verified = MarketSource::verify(&signed, &key.verifying_key().to_bytes())?;
    assert_eq!(verified.repository, "demo/signed");
    assert!(!verified.custom);
    assert!(
        MarketSource::verify(
            &signed,
            &SigningKey::from_bytes(&[55; 32]).verifying_key().to_bytes()
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn the_official_marketplace_entered_by_hand_is_the_official_one() -> Result<()> {
    let official = MarketSource::official()?;
    let by_hand = MarketSource::custom(&official.repository.to_uppercase(), "")?;
    assert!(by_hand.custom);
    assert_eq!(by_hand.settled(), official);
    let key = STANDARD.encode(SigningKey::from_bytes(&[56; 32]).verifying_key().to_bytes());
    for other in [
        MarketSource::custom(&official.repository, &key)?,
        MarketSource::custom("demo/store", "")?,
    ] {
        assert_eq!(other.clone().settled(), other);
    }
    Ok(())
}
