//! Explicit detail requests only: never decode catalog images or walk storage at startup.
use super::*;
use std::io::Cursor;

const SCREEN_LIMIT: u64 = 4 * 1024 * 1024;

pub(crate) fn screenshot(m: &Manifest, archive_path: Option<&Path>) -> Result<image::RgbaImage> {
    validate(m)?;
    let path = &m.meta.screenshot;
    let hash = m
        .files
        .get(path)
        .context("截图未声明 / Missing screenshot")?;
    let mut bytes = Vec::new();
    if let Some(zip) = archive_path {
        let mut package = archive::archive(open(zip)?)?;
        let file = package.by_name(path)?;
        ensure!(file.size() <= SCREEN_LIMIT, "截图过大 / Preview too large");
        file.take(SCREEN_LIMIT + 1).read_to_end(&mut bytes)?;
    } else {
        let file = crate::model::data_dir()?
            .join("plugins/installed")
            .join(&m.id)
            .join(&m.version)
            .join(path);
        bytes = read_limited(open(&file)?, SCREEN_LIMIT)?;
    }
    ensure!(
        bytes.len() as u64 <= SCREEN_LIMIT && format!("{:x}", Sha256::digest(&bytes)) == *hash,
        "截图校验失败，请刷新 / Preview changed; refresh first"
    );
    let mut reader = image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let mut pixels = reader.decode()?.into_rgba8();
    for px in pixels.pixels_mut() {
        px.0.swap(0, 2);
    }
    Ok(pixels)
}

pub(crate) fn storage_size(id: &str) -> Result<u64> {
    validate_id(id)?;
    size(&crate::model::data_dir()?.join("plugins/storage").join(id))
}

fn size(root: &Path) -> Result<u64> {
    if let Err(e) = fs::symlink_metadata(root) {
        if e.kind() == std::io::ErrorKind::NotFound {
            return Ok(0);
        }
        return Err(e.into());
    }
    let mut left = 4096;
    let mut bytes = 0u64;
    let mut dirs = vec![root.to_owned()];
    while let Some(path) = dirs.pop() {
        ensure!(
            local_drive_metadata(&path).is_some_and(|m| m.is_dir()),
            "目录不安全 / Unsafe directory"
        );
        for e in fs::read_dir(&path)? {
            ensure!(left > 0, "数据条目过多 / Too many entries");
            left -= 1;
            let p = e?.path();
            let meta = local_drive_metadata(&p).context("不统计链接 / Links not supported")?;
            if meta.is_dir() {
                dirs.push(p);
            } else if meta.is_file() {
                bytes = bytes.checked_add(meta.len()).context("Size overflow")?;
            }
        }
    }
    Ok(bytes)
}

#[test]
fn storage_counts_regular_files_in_subfolders_only() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let child = tmp.path().join("child");
    assert_eq!(size(&child)?, 0);
    fs::create_dir(&child)?;
    fs::write(tmp.path().join("a"), b"one")?;
    fs::write(child.join("b"), b"two")?;
    assert_eq!(size(tmp.path())?, 6);
    Ok(())
}
