use super::{MANIFEST, MAX_BYTES, MAX_ENTRIES, Manifest, SIGNATURE, open, safe_path, verify_inner};
use crate::local_fs::local_drive_metadata;
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};
use zip::ZipArchive;

// v1 只接受无归档注释的单卷 ZIP32。在 ZIP 库按文件名归并之前读取原始计数，
// 限制分配并检测带有两个同名清单（或其它同名文件）的歧义归档。
pub(super) fn archive(file: File) -> Result<ZipArchive<BufReader<File>>> {
    ensure!(
        file.metadata()?.len() >= 42,
        "插件包为空或不完整，请重新选择 .fdplug 文件 / Incomplete plugin package"
    );
    let mut reader = BufReader::new(file);
    reader.seek(SeekFrom::End(-42))?;
    let mut trailer = [0u8; 42];
    reader.read_exact(&mut trailer)?;
    let end = &trailer[20..];
    let count = u16::from_le_bytes([end[10], end[11]]) as usize;
    ensure!(
        &end[..8] == b"PK\x05\x06\0\0\0\0"
            && end[20..] == [0; 2]
            && &trailer[..4] != b"PK\x06\x07"
            && end[8..10] == end[10..12]
            && (2..=MAX_ENTRIES).contains(&count),
        "不是受支持的插件 ZIP 包，或文件数量超限"
    );
    reader.rewind()?;
    let mut zip = ZipArchive::new(reader)?;
    ensure!(
        zip.offset() == 0 && zip.len() == count && zip.comment().is_empty(),
        "插件包结构无效或文件名重复"
    );
    let mut paths = HashSet::new();
    let mut remaining = MAX_BYTES;
    let central = zip.central_directory_start();
    for index in 0..count {
        let entry = zip.by_index_raw(index)?;
        let raw = entry.name();
        let path = raw.strip_suffix('/').unwrap_or(raw);
        ensure!(
            entry.name_raw() == raw.as_bytes()
                && safe_path(path)
                && paths.insert(path.to_ascii_lowercase()),
            "非法插件路径或重名条目"
        );
        let kind = entry.unix_mode().unwrap_or_default() & 0o170000;
        let dir = entry.is_dir();
        ensure!(
            !entry.encrypted()
                && !entry.is_symlink()
                && (kind == 0 || kind == if dir { 0o040000 } else { 0o100000 }),
            "插件包禁止链接、加密及特殊文件"
        );
        let limit = match path {
            _ if dir => 0,
            MANIFEST => 256 * 1024,
            SIGNATURE => 4096,
            _ => MAX_BYTES,
        };
        ensure!(
            entry.size() <= limit.min(remaining)
                && entry
                    .data_start()
                    .checked_add(entry.compressed_size())
                    .is_some_and(|end| end <= central),
            "插件包大小或数据范围异常"
        );
        remaining -= entry.size();
    }
    ensure!(
        zip.index_for_name(MANIFEST).is_some() && !zip.has_overlapping_files()?,
        "插件清单缺失或归档内容重叠"
    );
    Ok(zip)
}

// 调用方持有独占的新建临时目录，校验全部通过后才发布；失败由临时目录所有者统一清理。
// 社区插件包由作者打包，本身没有签名。目录附带对清单的签名，写进安装目录后，
// 以后每次启动都能和官方插件一样重新验签。
pub(in crate::plugins) fn unpack(
    path: &Path,
    dest: &Path,
    trusted: super::Trust<'_>,
    signature: Option<&str>,
) -> Result<(Manifest, super::Origin)> {
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("fdplug")),
        "请选择 .fdplug 文件"
    );
    ensure!(
        local_drive_metadata(dest).is_some_and(|m| m.is_dir())
            && fs::read_dir(dest)?.next().is_none(),
        "插件暂存目录不安全或不为空"
    );
    let mut zip = archive(open(path)?)?;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        let mut output = dest.to_path_buf();
        let mut parts = entry.name().trim_end_matches('/').split('/').peekable();
        while let Some(part) = parts.next() {
            output.push(part);
            if parts.peek().is_none() && !entry.is_dir() {
                break;
            }
            match fs::create_dir(&output) {
                Ok(()) => {}
                Err(e)
                    if e.kind() == io::ErrorKind::AlreadyExists
                        && local_drive_metadata(&output).is_some_and(|m| m.is_dir()) => {}
                Err(e) => return Err(e.into()),
            }
        }
        if !entry.is_dir() {
            let mut file = File::create_new(output)?;
            let size = entry.size();
            ensure!(
                io::copy(&mut entry.take(size + 1), &mut file)? == size,
                "插件文件实际大小与声明不符"
            );
            file.sync_all()?;
        }
    }
    if let Some(signature) = signature {
        let mut file = File::create_new(dest.join(SIGNATURE))
            .context("社区插件包不应自带签名 / Community packages must be unsigned")?;
        file.write_all(&serde_json::to_vec(
            &serde_json::json!({ "signature": signature }),
        )?)?;
        file.sync_all()?;
    }
    verify_inner(dest, trusted, true)
}
