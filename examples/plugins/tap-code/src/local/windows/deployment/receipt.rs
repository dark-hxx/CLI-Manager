//! Bind a user-pinned archive to its installed executable. Never take an
//! executable hash or a receipt from inside the downloaded bundle.
use super::*;
use std::io::{Seek, SeekFrom};

const RECORD: &str = ".cli-manager-core.dpapi";
const LEGACY_RECORD: &str = ".fardock-core.dpapi";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    release: String,
    archive_sha256: String,
    server_sha256: String,
}

pub(super) fn register(folder: &Path, source: &Source) -> Result<()> {
    directory(folder)?;
    let mut file = locked(&folder.join("tap-code-server.exe"), 128 << 20)?;
    let mut header = [0u8; 64];
    file.read_exact(&mut header)?;
    let offset = u32::from_le_bytes(header[60..].try_into()?);
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut signature = [0u8; 6];
    file.read_exact(&mut signature)?;
    ensure!(
        &header[..2] == b"MZ" && &signature == b"PE\0\0\x64\x86",
        "需要 Windows x64 内核 / Expected a Windows x64 Core"
    );
    file.rewind()?;
    let mut sha = Sha256::new();
    std::io::copy(&mut file, &mut sha)?;
    let receipt = Receipt {
        release: source.version.clone(),
        archive_sha256: source.hash().into(),
        server_sha256: format!("{:x}", sha.finalize()),
    };
    // Service operations only run known management code. A fork can replace
    // its executable, but cannot introduce new installation/removal commands.
    let mut uninstall = Vec::new();
    locked(&folder.join("uninstall.ps1"), 128 << 10)?.read_to_end(&mut uninstall)?;
    ensure!(
        format!("{:x}", Sha256::digest(&uninstall)) == UNINSTALL,
        "卸载脚本不兼容 / Incompatible uninstall script"
    );
    let blob = crate::core::crypt(serde_json::to_vec(&receipt)?, true)?;
    let mut record = File::create_new(folder.join(RECORD))?;
    record.write_all(&blob)?;
    record.sync_all()?;
    Ok(())
}

pub(super) fn same_package(previous: &Path, staged: &Path, version: &str) -> Result<()> {
    ensure!(
        read(previous, version)?.archive_sha256 == read(staged, version)?.archive_sha256,
        "同版本下已有不同的包，请换用独立版本号 / Different package, use a unique version"
    );
    Ok(())
}

pub(super) fn archive(folder: &Path, version: &str) -> Result<String> {
    Ok(read(folder, version)?.archive_sha256)
}

pub(super) fn load(folder: &Path, version: &str) -> Result<String> {
    Ok(read(folder, version)?.server_sha256)
}

fn read(folder: &Path, version: &str) -> Result<Receipt> {
    directory(folder)?;
    let mut blob = vec![];
    // Only an absent record permits a legacy read, not invalid data or a link.
    let mut path = folder.join(RECORD);
    if !exists(&path)? {
        path = folder.join(LEGACY_RECORD);
    }
    locked(&path, 4096)
        .context(UNVERIFIED)?
        .read_to_end(&mut blob)?;
    let receipt: Receipt = serde_json::from_slice(&crate::core::crypt(blob, false)?)?;
    ensure!(
        receipt.release == version
            && [&receipt.server_sha256, &receipt.archive_sha256]
                .iter()
                .all(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())),
        UNVERIFIED
    );
    Ok(receipt)
}

#[test]
fn legacy_receipt_requires_matching_release_and_never_masks_invalid_record() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let receipt = Receipt {
        release: "test.7".into(),
        archive_sha256: "a".repeat(64),
        server_sha256: "b".repeat(64),
    };
    let blob = crate::core::crypt(serde_json::to_vec(&receipt)?, true)?;
    fs::write(dir.join(LEGACY_RECORD), &blob)?;
    assert_eq!(load(dir, "test.7")?, receipt.server_sha256);
    assert_eq!(archive(dir, "test.7")?, receipt.archive_sha256);
    assert!(load(dir, "test.8").is_err());
    assert!(!dir.join(RECORD).exists());
    fs::write(dir.join(RECORD), b"invalid")?;
    assert!(load(dir, "test.7").is_err());
    assert_eq!(fs::read(dir.join(LEGACY_RECORD))?, blob);
    Ok(())
}

#[test]
#[ignore = "TAP_QA_FORK_ROOT: local fork with a compiled Windows binary and scripts"]
fn isolated_custom_release() -> Result<()> {
    use std::io::Seek;
    use zip::{ZipWriter, write::SimpleFileOptions};
    let repo =
        PathBuf::from(std::env::var_os("TAP_QA_FORK_ROOT").context("Missing isolated fork")?);
    let temp = tempfile::tempdir()?;
    let mut zip = ZipWriter::new(tempfile::tempfile()?);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("tap-code/tap-code-server.exe", options)?;
    std::io::copy(
        &mut File::open(repo.join("server/target/debug/tap-code-server.exe"))?,
        &mut zip,
    )?;
    for name in ["tap-code.ps1", "uninstall.ps1"] {
        zip.start_file(format!("tap-code/{name}"), options)?;
        let text = fs::read_to_string(repo.join("scripts").join(name))?;
        write!(
            zip,
            "\u{feff}{}",
            text.trim_start_matches('\u{feff}').replace("\r\n", "\n")
        )?;
    }
    let mut archive = zip.finish()?;
    archive.rewind()?;
    let mut sha = Sha256::new();
    std::io::copy(&mut archive, &mut sha)?;
    let local = temp.path().join("local");
    let roaming = temp.path().join("roaming");
    create(&local)?;
    create(&roaming)?;
    let mut source = Source {
        version: "pre-0.0.4-gpui.1".into(),
        digest: format!("{:x}", sha.finalize()),
        ..Source::default()
    };
    let root = local.join("tapqa");
    archive.rewind()?;
    deploy(
        "component.install",
        &local,
        &roaming,
        "tapqa",
        Some(archive.try_clone()?),
        &source,
    )?;
    fs::write(root.join("data/preserve"), "test")?;
    let old = root.join("releases").join(&source.version);
    source.version = "pre-0.0.4-gpui.2".into();
    let mut invalid = source.clone();
    invalid.digest = "0".repeat(64);
    archive.rewind()?;
    assert!(
        deploy(
            "component.update",
            &local,
            &roaming,
            "tapqa",
            Some(archive.try_clone()?),
            &invalid
        )
        .is_err()
    );
    assert_eq!(root.join("current").canonicalize()?, old.canonicalize()?);
    archive.rewind()?;
    deploy(
        "component.update",
        &local,
        &roaming,
        "tapqa",
        Some(archive.try_clone()?),
        &source,
    )?;
    let target = root.join("releases").join(&source.version);
    assert_eq!(root.join("current").canonicalize()?, target.canonicalize()?);
    assert_eq!(fs::read(root.join("data/preserve"))?, b"test");
    assert_eq!(version(&root)?.as_deref(), Some(source.version.as_str()));
    let server = target.join("tap-code-server.exe");
    checked_image(&server, &source.version)?;
    assert!(load(&target, "another").is_err());
    archive.rewind()?;
    source.version = "pre-0.0.4-gpui.1".into();
    deploy(
        "component.update",
        &local,
        &roaming,
        "tapqa",
        Some(archive),
        &source,
    )?;
    assert_eq!(root.join("current").canonicalize()?, old.canonicalize()?);
    source.version = "pre-0.0.4-gpui.2".into();
    fs::write(&server, b"tampered")?;
    assert!(checked_image(&server, &source.version).is_err());
    assert!(verified(&target, &source.version).is_err());
    fs::remove_dir(root.join("current"))?;
    Ok(())
}
