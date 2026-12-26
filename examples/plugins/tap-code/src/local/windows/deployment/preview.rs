//! Read a bounded local archive without extracting, running or trusting it.
use super::*;

pub(super) fn guard_parents(path: &Path) -> Result<Vec<File>> {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    // Callers have validated a local drive-letter path with Source::local_zip.
    let drive = path.to_str().context("Invalid path")?.as_bytes()[0];
    let root = [drive as u16, 58, 92, 0];
    // SAFETY: NUL-terminated drive root, valid through the call.
    ensure!(
        matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3),
        "请将 ZIP 复制到本机磁盘 / Use a local disk"
    );
    path.ancestors()
        .skip(1)
        .filter(|p| p.parent().is_some())
        .map(directory)
        .collect()
}

fn check_sidecar(path: &Path, digest: &str) -> Result<bool> {
    let mut sidecar = path.as_os_str().to_owned();
    sidecar.push(".sha256");
    let sidecar = Path::new(&sidecar);
    if !exists(sidecar)? {
        return Ok(false);
    }
    let mut content = String::new();
    locked(sidecar, 4096)?.read_to_string(&mut content)?;
    let line = content.trim_start_matches('\u{feff}').trim();
    let (hash, name) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    ensure!(
        hash.eq_ignore_ascii_case(digest)
            && (name.is_empty()
                || path.file_name().and_then(|s| s.to_str())
                    == Some(name.trim_start().trim_start_matches('*'))),
        "同名 .sha256 与 ZIP 不匹配，请核对来源 / Companion checksum mismatch"
    );
    Ok(true)
}

impl Source {
    pub(crate) fn preview_zip(&mut self) -> Result<bool> {
        let path = self
            .local_zip()?
            .context("请选择本机 ZIP / Choose a local ZIP")?;
        let _guards = guard_parents(path)?;
        let mut file = locked(path, 128 << 20).context("无法打开本机 ZIP / Cannot open ZIP")?;
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash)?;
        let digest = format!("{:x}", hash.finalize());
        let matched = check_sidecar(path, &digest)?;
        let mut zip = zip::ZipArchive::new(file).context("无效的 ZIP / Invalid ZIP")?;
        ensure!(
            zip.len() <= 1024 && zip.index_for_name("tap-code/tap-code-server.exe").is_some(),
            "不是 Windows 内核包 / Not a Windows Core archive"
        );
        let named = path
            .file_name()
            .and_then(|v| v.to_str())
            .and_then(|n| {
                n.strip_prefix("tap-code-core-")
                    .or_else(|| n.strip_prefix("tap-code-kernel-"))
            })
            .and_then(|n| n.strip_suffix("-windows-x64.zip"));
        let version = if zip.index_for_name("tap-code/release.json").is_some() {
            let meta: Value =
                serde_json::from_reader(zip.by_name("tap-code/release.json")?.take(16385))
                    .context("无效的内核版本信息 / Invalid release metadata")?;
            let version = meta["version"]
                .as_str()
                .context("缺少版本号 / Missing release version")?;
            ensure!(
                meta.get("platform").is_none_or(|v| v == "windows-x64")
                    && named.is_none_or(|n| n == version),
                "内核平台或版本与文件名不符 / Platform or version mismatch"
            );
            version.to_owned()
        } else {
            named
                .context("无法识别版本，请使用标准内核包文件名 / Expected a versioned Core ZIP")?
                .to_owned()
        };
        ensure!(
            self.digest.is_empty() || self.digest.eq_ignore_ascii_case(&digest),
            "文件与已确认的 SHA-256 不符 / ZIP differs from the pinned digest"
        );
        self.version = version;
        self.digest = digest;
        self.validate()?;
        Ok(matched)
    }
}

#[test]
fn preview_reads_metadata_and_rejects_wrong_checksums_and_renamed_builds() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("测试 archive.zip");
    let mut zip = zip::ZipWriter::new(File::create(&path)?);
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("tap-code/tap-code-server.exe", options)?;
    zip.write_all(b"fixture")?;
    zip.start_file("tap-code/release.json", options)?;
    zip.write_all(br#"{"version":"qa.7","platform":"windows-x64"}"#)?;
    drop(zip.finish()?);
    let mut s = Source {
        url: path.display().to_string(),
        ..Default::default()
    };
    assert!(!s.preview_zip()?);
    assert_eq!(s.version, "qa.7");
    let side = path.with_extension("zip.sha256");
    fs::write(&side, format!("{}  测试 archive.zip\n", s.digest))?;
    assert!(s.preview_zip()?);
    fs::write(&side, "0".repeat(64))?;
    assert!(s.preview_zip().is_err());
    let renamed = dir.path().join("tap-code-core-qa.8-windows-x64.zip");
    fs::copy(&path, &renamed)?;
    s.url = renamed.display().to_string();
    assert!(s.preview_zip().is_err());
    Ok(())
}
