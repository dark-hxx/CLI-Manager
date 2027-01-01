//! 图片解码、方向校正和落盘只在后台做。附件文件名不使用剪贴板传入的文本或文件名。
use super::{Content, Destination, Issue};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::{
    fs::File,
    io::{Cursor, Read, Seek, Write},
    path::Path,
};
use tempfile::TempPath;

const MAX_FILES: usize = 8;
const MAX_BYTES: usize = 20 * 1024 * 1024;
const MAX_PIXELS: u64 = 40_000_000;
const MAX_NATIVE: usize = MAX_PIXELS as usize * 4 + 1024 * 1024;

pub(crate) fn load_image(path: &Path) -> Result<DynamicImage, &'static str> {
    read_image_file(path).map_err(reason)
}

pub(crate) fn decode_picture(bytes: &[u8]) -> Result<DynamicImage, &'static str> {
    decode_image(bytes).map_err(reason)
}

fn reason(issue: Issue) -> &'static str {
    match issue {
        Issue::Limit => "image_too_large",
        Issue::Unavailable => "image_unavailable",
        _ => "image_unsupported",
    }
}

pub(super) fn decode_image(bytes: &[u8]) -> Result<DynamicImage, Issue> {
    if bytes.len() > MAX_NATIVE {
        return Err(Issue::Limit);
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| Issue::Unsupported)?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_NATIVE as u64);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| Issue::Unsupported)?;
    let (w, h) = decoder.dimensions();
    if w == 0
        || h == 0
        || u64::from(w) * u64::from(h) > MAX_PIXELS
        || decoder.total_bytes() > MAX_NATIVE as u64
    {
        return Err(Issue::Limit);
    }
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| Issue::Unsupported)?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Ok(image)
}

pub(super) fn image_extension(path: &Path) -> bool {
    let extension = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        extension.as_str(),
        "png"
            | "apng"
            | "jpg"
            | "jpeg"
            | "jfif"
            | "gif"
            | "webp"
            | "bmp"
            | "dib"
            | "tif"
            | "tiff"
            | "ico"
    )
}

fn read_image_file(path: &Path) -> Result<DynamicImage, Issue> {
    // These two OS-owned aliases are common in macOS pasteboard URLs. Do not
    // canonicalize the rest of the path: user-controlled links stay forbidden.
    #[cfg(target_os = "macos")]
    let physical = crate::platform::paths::physical(path);
    #[cfg(target_os = "macos")]
    let path = physical.as_deref().unwrap_or(path);
    if !image_extension(path) {
        return Err(Issue::Unsupported);
    }
    if !crate::local_fs::local_drive_metadata(path)
        .or_else(|| crate::wsl::metadata(path))
        .is_some_and(|m| m.is_file())
    {
        return Err(Issue::Unavailable);
    }
    let mut opts = File::options();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(path).map_err(|_| Issue::Unavailable)?;
    let meta = file.metadata().map_err(|_| Issue::Unavailable)?;
    if !meta.is_file() || crate::files::is_link(&meta) {
        return Err(Issue::Unavailable);
    }
    if meta.len() > MAX_BYTES as u64 {
        return Err(Issue::Limit);
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Issue::Unavailable)?;
    if bytes.len() > MAX_BYTES {
        return Err(Issue::Limit);
    }
    decode_image(&bytes)
}

fn save_image(mut image: DynamicImage) -> Result<TempPath, Issue> {
    let mut target = tempfile::Builder::new()
        .prefix("cli-manager-clipboard-")
        .suffix(".png")
        .tempfile()
        .map_err(|_| Issue::Write)?;
    // 直接写临时文件，避免大图在内存中再保留整份编码结果。
    for _ in 0..5 {
        let file = target.as_file_mut();
        file.set_len(0).map_err(|_| Issue::Write)?;
        file.rewind().map_err(|_| Issue::Write)?;
        image
            .write_to(&mut *file, ImageFormat::Png)
            .map_err(|_| Issue::Write)?;
        file.flush().map_err(|_| Issue::Write)?;
        let len = file.stream_position().map_err(|_| Issue::Write)?;
        if len <= MAX_BYTES as u64 {
            return Ok(target.into_temp_path());
        }
        let scale = (MAX_BYTES as f64 / len as f64).sqrt() * 0.9;
        let w = ((image.width() as f64 * scale) as u32).max(1);
        let h = ((image.height() as f64 * scale) as u32).max(1);
        image = image.thumbnail(w, h);
    }
    Err(Issue::Limit)
}

pub(super) struct Batch {
    pub inputs: Vec<String>,
    pub paths: Vec<TempPath>,
    pub warning: Option<Issue>,
}

pub(super) fn convert(content: Content, dest: &Destination) -> Result<Batch, Issue> {
    let mut files = Vec::new();
    let mut warning = None;
    match content {
        Content::Paths(paths) => {
            for path in paths.iter().take(MAX_FILES) {
                match read_image_file(path).and_then(save_image) {
                    Ok(file) => files.push(file),
                    Err(e) => {
                        warning.get_or_insert(e);
                    }
                }
            }
            if paths.len() > MAX_FILES {
                warning.get_or_insert(Issue::Count);
            }
        }
        Content::Image(bytes) => files.push(save_image(decode_image(&bytes)?)?),
        Content::Text(_) => return Err(Issue::Empty),
    }
    if files.is_empty() {
        return Err(warning.unwrap_or(Issue::Empty));
    }
    let paths: Vec<_> = files.iter().map(|f| f.to_path_buf()).collect();
    let inputs = if dest.shell == crate::model::Tool::Codex {
        paths
            .iter()
            .map(|path| dest.format(std::slice::from_ref(path)))
            .collect::<Result<_, _>>()?
    } else {
        vec![dest.format(&paths)?]
    };
    Ok(Batch {
        inputs,
        paths: files,
        warning,
    })
}
