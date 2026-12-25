//! Explicit detail requests only: never decode catalog images at startup.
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
