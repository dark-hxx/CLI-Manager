use crate::sprite::{H, W};
use std::{io, ptr::null_mut};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

pub struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    pub scale: i32,
}

impl Surface {
    pub fn new(scale: i32) -> io::Result<Self> {
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: W * scale,
            biHeight: -H * scale,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let info = BITMAPINFO {
            bmiHeader: header,
            ..Default::default()
        };
        let mut bits = null_mut();
        // SAFETY: the top-down DIB owns scale² × W × H aligned u32 pixels.
        // This UI thread keeps both handles alive until the DC is dropped.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Err(io::Error::last_os_error());
            }
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let surface = Self {
                dc,
                bitmap,
                bits: bits.cast(),
                scale,
            };
            if bitmap.is_null() || bits.is_null() || SelectObject(dc, bitmap).is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(surface)
        }
    }

    pub fn show(&mut self, hwnd: HWND, center: POINT, frame: &[u32]) -> io::Result<()> {
        let scale = self.scale;
        let size = SIZE {
            cx: W * scale,
            cy: H * scale,
        };
        let pos = POINT {
            x: center.x - size.cx / 2,
            y: center.y - size.cy / 2,
        };
        let blend = BLENDFUNCTION {
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        // SAFETY: no other thread touches the selected DIB. GDI completes any
        // outstanding read before we write new pixels to the same storage.
        unsafe {
            GdiFlush();
            let dst = std::slice::from_raw_parts_mut(self.bits, (size.cx * size.cy) as usize);
            if frame.len() == dst.len() {
                dst.copy_from_slice(frame);
            } else {
                if frame.len() != (W * H) as usize {
                    return Err(io::Error::other("Invalid pixel count"));
                }
                for (y, row) in dst.chunks_exact_mut(size.cx as usize).enumerate() {
                    let start = y / scale as usize * W as usize;
                    for (x, block) in row.chunks_exact_mut(scale as usize).enumerate() {
                        block.fill(frame[start + x]);
                    }
                }
            }
            if UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &pos,
                &size,
                self.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: release the DC before deleting its selected bitmap.
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
        }
    }
}
