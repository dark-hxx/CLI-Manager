//! 仅识别宿主可直接启动的本机二进制；不向 shell 分派脚本或关联文件。
use anyhow::{Result, ensure};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

#[cfg(windows)]
pub(super) fn verify(file: &mut File, _installing: bool) -> Result<()> {
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos)?;
    ensure!(&dos[..2] == b"MZ", "原生插件不是 Windows 可执行文件");
    let offset = u32::from_le_bytes(dos[60..64].try_into()?) as u64;
    file.seek(SeekFrom::Start(offset))?;
    let mut pe = [0u8; 26];
    file.read_exact(&mut pe)?;
    let flags = u16::from_le_bytes([pe[22], pe[23]]);
    ensure!(
        offset >= 64
            && &pe[..6] == b"PE\0\0\x64\x86"
            && flags & 0x2002 == 2
            && pe[24..26] == [0x0b, 0x02],
        "插件入口不是 Windows x64 可执行程序"
    );
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn verify(file: &mut File, installing: bool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let cpu: u32 = if cfg!(target_arch = "aarch64") {
        0x0100_000c
    } else {
        0x0100_0007
    };
    let mut header = [0u8; 16];
    file.read_exact(&mut header)?;
    let magic = u32::from_be_bytes(header[..4].try_into()?);
    if matches!(magic, 0xcafe_babe | 0xcafe_babf) {
        let count = u32::from_be_bytes(header[4..8].try_into()?);
        ensure!((1..=64).contains(&count), "无效的通用 Mach-O 文件");
        file.seek(SeekFrom::Start(8))?;
        let mut arch = [0u8; 32];
        for _ in 0..count {
            let wide = magic == 0xcafe_babf;
            file.read_exact(if wide { &mut arch } else { &mut arch[..20] })?;
            if arch[..4] == cpu.to_be_bytes() {
                let offset = if wide {
                    u64::from_be_bytes(arch[8..16].try_into()?)
                } else {
                    u32::from_be_bytes(arch[8..12].try_into()?) as u64
                };
                file.seek(SeekFrom::Start(offset))?;
                file.read_exact(&mut header)?;
                break;
            }
        }
    }
    ensure!(
        header[..4] == [0xcf, 0xfa, 0xed, 0xfe]
            && header[4..8] == cpu.to_le_bytes()
            && header[12..16] == [2, 0, 0, 0],
        "插件入口不是当前架构的 Mach-O 可执行程序"
    );
    if installing {
        file.set_permissions(std::fs::Permissions::from_mode(0o700))?;
    }
    ensure!(
        file.metadata()?.permissions().mode() & 0o7777 == 0o700,
        "原生插件执行权限异常"
    );
    Ok(())
}
