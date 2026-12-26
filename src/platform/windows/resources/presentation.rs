// Adapted from CLI-Manager f7dcaa76, src-tauri/src/features/system/resources.rs (AGPL-3.0-or-later).
use std::path::Path;
use std::{ffi::c_void, mem::size_of, os::windows::ffi::OsStrExt, ptr, slice};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, HGDIOBJ, SelectObject,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows_sys::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGetFileInfoW};
use windows_sys::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx, HICON};
const PROCESS_ICON_SIZE: i32 = 16;
fn normalize_display_text(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LangAndCodePage {
    language: u16,
    code_page: u16,
}

// 读取文件版本资源，按声明语言/代码页及英语回退组合寻找 FileDescription，再尝试 ProductName。
pub(crate) fn windows_file_display_name(path: &Path) -> Option<String> {
    let wide_path = path_wide_null(path);
    let mut handle = 0_u32;
    let size = unsafe { GetFileVersionInfoSizeW(wide_path.as_ptr(), &mut handle) };
    if size == 0 {
        return None;
    }

    let mut data = vec![0_u8; size as usize];
    if unsafe {
        GetFileVersionInfoW(
            wide_path.as_ptr(),
            0,
            size,
            data.as_mut_ptr() as *mut c_void,
        )
    } == 0
    {
        return None;
    }

    let mut pairs = windows_version_translations(&data);
    pairs.extend([(0x0409, 0x04b0), (0x0409, 0x04e4)]);
    for (language, code_page) in pairs {
        for field in ["FileDescription", "ProductName"] {
            let key = format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\{field}");
            if let Some(value) = windows_version_string(&data, &key) {
                return Some(value);
            }
        }
    }

    None
}

// 从有效 Windows 版本资源缓冲提取语言/代码页对，查询失败或无完整条目时返回空列表。
fn windows_version_translations(data: &[u8]) -> Vec<(u16, u16)> {
    let mut value_ptr: *mut c_void = ptr::null_mut();
    let mut len = 0_u32;
    let subblock = wide_null("\\VarFileInfo\\Translation");
    if unsafe {
        VerQueryValueW(
            data.as_ptr() as *const c_void,
            subblock.as_ptr(),
            &mut value_ptr,
            &mut len,
        )
    } == 0
        || value_ptr.is_null()
    {
        return Vec::new();
    }

    let count = (len as usize) / size_of::<LangAndCodePage>();
    if count == 0 {
        return Vec::new();
    }

    unsafe { slice::from_raw_parts(value_ptr as *const LangAndCodePage, count) }
        .iter()
        .map(|pair| (pair.language, pair.code_page))
        .collect()
}

// 按子键读取版本资源 UTF-16 字符串，截到首个 NUL 并过滤空文本；缓冲由系统版本 API 提供。
fn windows_version_string(data: &[u8], key: &str) -> Option<String> {
    let mut value_ptr: *mut c_void = ptr::null_mut();
    let mut len = 0_u32;
    let subblock = wide_null(key);
    if unsafe {
        VerQueryValueW(
            data.as_ptr() as *const c_void,
            subblock.as_ptr(),
            &mut value_ptr,
            &mut len,
        )
    } == 0
        || value_ptr.is_null()
        || len == 0
    {
        return None;
    }

    let raw = unsafe { slice::from_raw_parts(value_ptr as *const u16, len as usize) };
    let end = raw
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(raw.len());
    normalize_display_text(&String::from_utf16_lossy(&raw[..end]))
}

// 获取 Shell 小图标并转为 16×16 BMP，转换后销毁获得的 HICON，不将句柄交给调用方。
pub(crate) fn windows_file_icon_bmp(path: &Path) -> Option<Vec<u8>> {
    let wide_path = path_wide_null(path);
    let mut info = SHFILEINFOW::default();
    let result = unsafe {
        SHGetFileInfoW(
            wide_path.as_ptr(),
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON,
        )
    };
    if result == 0 || info.hIcon.is_null() {
        return None;
    }

    let bytes = unsafe { icon_to_bmp_bytes(info.hIcon, PROCESS_ICON_SIZE) };
    unsafe {
        DestroyIcon(info.hIcon);
    }
    bytes
}

// 将有效 HICON 绘制到顶向下 32 位 DIB 并复制像素，正常收尾恢复选中对象并释放位图/DC。
// 调用方须保证图标有效、尺寸为可分配的正值，并自行管理传入 HICON 的生命周期。
unsafe fn icon_to_bmp_bytes(icon: HICON, size: i32) -> Option<Vec<u8>> {
    // SAFETY: caller provides a live HICON, dimensions are fixed at 16x16.
    unsafe {
        let hdc = CreateCompatibleDC(ptr::null_mut());
        if hdc.is_null() {
            return None;
        }

        let mut bitmap_info = BITMAPINFO::default();
        bitmap_info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bitmap_info.bmiHeader.biWidth = size;
        bitmap_info.bmiHeader.biHeight = -size;
        bitmap_info.bmiHeader.biPlanes = 1;
        bitmap_info.bmiHeader.biBitCount = 32;
        bitmap_info.bmiHeader.biCompression = BI_RGB;

        let mut bits: *mut c_void = ptr::null_mut();
        let bitmap = CreateDIBSection(
            hdc,
            &bitmap_info,
            DIB_RGB_COLORS,
            &mut bits,
            ptr::null_mut(),
            0,
        );
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(hdc);
            return None;
        }

        let previous = SelectObject(hdc, bitmap as HGDIOBJ);
        let drawn = DrawIconEx(hdc, 0, 0, icon, size, size, 0, ptr::null_mut(), DI_NORMAL) != 0;

        let bytes = if drawn {
            let pixel_len = (size as usize) * (size as usize) * 4;
            let pixels = slice::from_raw_parts(bits as *const u8, pixel_len).to_vec();
            Some(build_bmp_data(size, &pixels))
        } else {
            None
        };

        if !previous.is_null() {
            SelectObject(hdc, previous);
        }
        DeleteObject(bitmap as HGDIOBJ);
        DeleteDC(hdc);

        bytes
    }
}

// 将现有 32 位顶向下像素拼为 BMP 文件头、信息头与数据；不校验尺寸和像素长度的一致性。
fn build_bmp_data(size: i32, pixels: &[u8]) -> Vec<u8> {
    let header_size = 14_u32 + size_of::<BITMAPINFOHEADER>() as u32;
    let file_size = header_size + pixels.len() as u32;
    let mut out = Vec::with_capacity(file_size as usize);

    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());
    out.extend_from_slice(&(size_of::<BITMAPINFOHEADER>() as u32).to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&(-size).to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&32_u16.to_le_bytes());
    out.extend_from_slice(&BI_RGB.to_le_bytes());
    out.extend_from_slice(&(pixels.len() as u32).to_le_bytes());
    out.extend_from_slice(&0_i32.to_le_bytes());
    out.extend_from_slice(&0_i32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(pixels);

    out
}

// 以 Windows 原生宽字符编码路径并追加 NUL，供 Win32 API 使用，不规范化路径。
fn path_wide_null(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
