//! 只在统计标题栏的复制事件里读取本窗口。预绘制阶段仅记录本帧布局。
use super::*;
use crate::{platform::file_clipboard, workspace::Page};
use gpui::{Bounds, Pixels, Point, Size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::Cell, rc::Rc};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLR_INVALID, CreateCompatibleDC,
            CreateDIBSection, DIB_RGB_COLORS, DeleteDC, GdiFlush, GetPixel, HBITMAP, HDC,
            SelectObject,
        },
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::{
            GetClientRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
            PW_RENDERFULLCONTENT,
        },
    },
    core::Owned,
};

// windows 将此 User32 函数放在未启用的 Win32_Storage_Xps 中。
#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(hwnd: HWND, dc: HDC, flags: u32) -> i32;
}
const PW_CLIENTONLY: u32 = 1;
const MAX_PIXELS: i32 = 16 * 1024 * 1024; // 32 位位图最多占用 64 MiB。

#[derive(Clone, Copy)]
struct Frame {
    visible: Bounds<Pixels>,
    marker: Point<Pixels>,
    viewport: Size<Pixels>,
    scale: f32,
}

impl Workspace {
    pub(super) fn with_stats_screenshot(
        &self,
        body: Div,
        header: Div,
        indicator: u32,
        theme: Theme,
        cx: &Context<Self>,
    ) -> (Div, Div) {
        let marker = Rc::new(Cell::new(None));
        let target = marker.clone();
        let header = header.on_children_prepainted(move |children, _, _| {
            target.set(children.first().map(|bounds| bounds.center()));
        });
        let frame = Rc::new(Cell::new(None));
        let measured = frame.clone();
        let body = body.on_children_prepainted(move |children, window, _| {
            // 只取标题栏和滚动视口，不含合并标签、相邻的 Git 面板或滚动区外的卡片。
            let [title, scroll] = children.as_slice() else {
                measured.set(None);
                return;
            };
            measured.set(marker.get().map(|marker| Frame {
                visible: title.union(scroll).intersect(&window.content_mask().bounds),
                marker,
                viewport: window.viewport_size(),
                scale: window.scale_factor(),
            }));
        });
        let button = header_button("stats-screenshot", camera(theme.sub), theme)
            .tooltip(
                theme.tip(self.t("复制统计面板可见区域截图", "Copy visible stats as an image")),
            )
            .on_click(cx.listener(move |ui, _, window, cx| {
                if ui.page != Page::Desk
                    || !ui.is_stats_open()
                    || ui.preferences.side_view != SideView::Stats
                {
                    return;
                }
                let message = match copy(window, frame.get(), indicator) {
                    Ok(()) => ui.t("统计截图已复制", "Stats image copied"),
                    Err(Failure::Window) => ui.t(
                        "统计面板或窗口已变化，请重试",
                        "The stats panel or window changed. Try again.",
                    ),
                    Err(Failure::Capture) => ui.t(
                        "无法获取统计面板截图，请重试",
                        "Couldn't capture the stats panel. Try again.",
                    ),
                    Err(Failure::Clipboard) => ui.t(
                        "无法写入剪贴板，请重试",
                        "Couldn't write to the clipboard. Try again.",
                    ),
                };
                ui.show(message, cx);
            }));
        (body, header.child(button))
    }
}

fn camera(color: u32) -> Div {
    let outline = |shape: Div| shape.border_1().border_color(rgb(color));
    col()
        .items_center()
        .child(outline(gpui::div().w(px(5.)).h(px(2.)).rounded_t_sm()).border_b_0())
        .child(
            outline(row().w(px(12.)).h(px(9.)).justify_center().rounded(px(2.)))
                .child(outline(gpui::div().size(px(5.)).rounded_full())),
        )
}

enum Failure {
    Window,
    Capture,
    Clipboard,
}

fn current_client(window: &Window) -> Option<(HWND, RECT)> {
    let RawWindowHandle::Win32(native) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    let hwnd = HWND(native.hwnd.get() as _);
    let mut pid = 0;
    let mut client = RECT::default();
    // 句柄来自这次点击所在的 GPUI 窗口，且必须仍属于当前进程的 UI 线程。
    unsafe {
        if GetWindowThreadProcessId(hwnd, Some(&mut pid)) != GetCurrentThreadId()
            || pid != std::process::id()
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
        {
            return None;
        }
        GetClientRect(hwnd, &mut client).ok()?;
    }
    Some((hwnd, client))
}

fn copy(window: &Window, frame: Option<Frame>, indicator: u32) -> Result<(), Failure> {
    let frame = frame
        .filter(|f| f.viewport == window.viewport_size() && f.scale == window.scale_factor())
        .ok_or(Failure::Window)?;
    let (hwnd, client) = current_client(window).ok_or(Failure::Window)?;
    let region = frame.region(client).ok_or(Failure::Window)?;
    let image = capture(hwnd, client, region, indicator).ok_or(Failure::Capture)?;
    if current_client(window) != Some((hwnd, client)) {
        return Err(Failure::Window);
    }
    // 取图和校验都成功后才打开剪贴板。
    file_clipboard::publish_image(hwnd.0, &image).map_err(|_| Failure::Clipboard)
}

#[derive(Debug, PartialEq)]
struct Region {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    marker_x: i32,
    marker_y: i32,
    outside_x: i32,
}

impl Frame {
    fn region(self, client: RECT) -> Option<Region> {
        let physical = |px: Pixels| f32::from(px) * self.scale;
        if !self.scale.is_finite()
            || self.scale <= 0.
            || ![
                self.visible.left(),
                self.visible.top(),
                self.visible.right(),
                self.visible.bottom(),
                self.marker.x,
                self.marker.y,
            ]
            .into_iter()
            .all(|v| physical(v).is_finite())
            || physical(self.viewport.width).round() as i32 != client.right
            || physical(self.viewport.height).round() as i32 != client.bottom
        {
            return None;
        }
        // 分数 DPI 下向内取整，不能多带相邻终端的一列像素。
        let left = (physical(self.visible.left()).ceil() as i32).max(0);
        let top = (physical(self.visible.top()).ceil() as i32).max(0);
        let right = (physical(self.visible.right()).floor() as i32).min(client.right);
        let bottom = (physical(self.visible.bottom()).floor() as i32).min(client.bottom);
        if right <= left || bottom <= top || (right - left).checked_mul(bottom - top)? > MAX_PIXELS
        {
            return None;
        }
        let x = physical(self.marker.x).floor() as i32;
        let y = physical(self.marker.y).floor() as i32;
        // 在直径 8 的状态点外取一个背景色样本。
        let offset = (7. * self.scale).round() as i32;
        if x < left || x >= right || y < top || y >= bottom || x - left < offset {
            return None;
        }
        Some(Region {
            left,
            top,
            width: right - left,
            height: bottom - top,
            marker_x: x - left,
            marker_y: y - top,
            outside_x: x - left - offset,
        })
    }
}

fn pixels(width: i32, height: i32) -> Option<usize> {
    let area = width.checked_mul(height)?;
    (width > 0 && height > 0 && area <= MAX_PIXELS).then_some(area as usize)
}

fn dib(width: i32, height: i32) -> Option<(Owned<HBITMAP>, *mut u32)> {
    pixels(width, height)?;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let bitmap = unsafe {
        Owned::new(CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?)
    };
    (!bits.is_null()).then_some((bitmap, bits.cast()))
}

// 从自顶向下的整窗像素裁出 region，打包为 CF_DIB。行序用自底向上，部分程序不认负高度。
fn pack(source: &[u32], width: i32, region: &Region) -> Option<Vec<u8>> {
    let area = pixels(region.width, region.height)?;
    let (left, top) = (
        usize::try_from(region.left).ok()?,
        usize::try_from(region.top).ok()?,
    );
    let (stride, columns) = (usize::try_from(width).ok()?, region.width as usize);
    if left + columns > stride {
        return None;
    }
    let mut dib = Vec::with_capacity(size_of::<BITMAPINFOHEADER>() + area * 4);
    for field in [
        size_of::<BITMAPINFOHEADER>() as u32,
        region.width as u32,
        region.height as u32,
        1 | 32 << 16, // biPlanes 与 biBitCount 各占 16 位。
        BI_RGB.0,
        area as u32 * 4,
        0,
        0,
        0,
        0,
    ] {
        dib.extend(field.to_le_bytes());
    }
    for row in (top..top + region.height as usize).rev() {
        let start = row * stride + left;
        for pixel in source.get(start..start + columns)? {
            // BI_RGB 的高字节未定义，仍有程序把它当透明度，统一写成不透明。
            dib.extend((pixel | 0xff00_0000).to_le_bytes());
        }
    }
    Some(dib)
}

fn capture(hwnd: HWND, client: RECT, region: Region, indicator: u32) -> Option<Vec<u8>> {
    // 部分 Windows 合成器忽略内存 DC 的原点偏移。只从本窗口客户区取图，
    // 核对标题栏标记后将可见面板单独复制，剪贴板不持有整窗位图。
    let width = client.right;
    let height = client.bottom;
    let area = pixels(width, height)?;
    if region.left < 0
        || region.top < 0
        || region.left.checked_add(region.width)? > width
        || region.top.checked_add(region.height)? > height
    {
        return None;
    }
    let (window, source) = dib(width, height)?;
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let previous = SelectObject(dc, (*window).into());
        let y = region.top + region.marker_y;
        let ok = !previous.is_invalid()
            && PrintWindow(hwnd, dc, PW_CLIENTONLY | PW_RENDERFULLCONTENT) != 0
            && GdiFlush().as_bool()
            && valid_indicator(
                GetPixel(dc, region.left + region.marker_x, y).0,
                GetPixel(dc, region.left + region.outside_x, y).0,
                indicator,
            );
        let restored = !previous.is_invalid() && !SelectObject(dc, previous).is_invalid();
        let released = DeleteDC(dc).as_bool();
        if !(ok && restored && released) {
            return None;
        }
        // window 存活期间 source 指向 area 个像素，GdiFlush 后不再有 GDI 写入。
        pack(std::slice::from_raw_parts(source, area), width, &region)
    }
}

// 用当前主题的实心状态点及其外侧背景检查取图位置。GDI COLORREF 为 BGR。
fn valid_indicator(center: u32, outside: u32, expected: u32) -> bool {
    if center == CLR_INVALID || outside == CLR_INVALID || center == outside {
        return false;
    }
    let [r, g, b, _] = center.to_le_bytes();
    let [_, red, green, blue] = expected.to_be_bytes();
    r.abs_diff(red) <= 12 && g.abs_diff(green) <= 12 && b.abs_diff(blue) <= 12
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    fn layout() -> (Frame, RECT) {
        (
            Frame {
                visible: Bounds::new(point(px(700.25), px(41.25)), size(px(276.), px(600.))),
                marker: point(px(720.25), px(59.25)),
                viewport: size(px(1000.), px(680.)),
                scale: 1.25,
            },
            RECT {
                right: 1250,
                bottom: 850,
                ..Default::default()
            },
        )
    }

    #[test]
    fn fractional_dpi_rounds_inward_and_clips_to_current_client() {
        let (mut frame, client) = layout();
        let crop = frame.region(client).unwrap();
        assert_eq!(
            (crop.left, crop.top, crop.width, crop.height),
            (876, 52, 344, 749)
        );
        assert_eq!((crop.marker_x, crop.marker_y, crop.outside_x), (24, 22, 15));
        frame.visible.size = size(px(400.), px(800.));
        let crop = frame.region(client).unwrap();
        assert_eq!(crop.left + crop.width, client.right);
        assert_eq!(crop.top + crop.height, client.bottom);
    }

    #[test]
    fn rejects_resized_empty_and_misaligned_panels() {
        let (mut frame, client) = layout();
        assert!(
            frame
                .region(RECT {
                    right: 1249,
                    ..client
                })
                .is_none()
        );
        frame.visible.size.height = px(0.);
        assert!(frame.region(client).is_none());
        frame.visible.size.height = px(600.);
        frame.marker.x = px(400.);
        assert!(frame.region(client).is_none());
    }

    #[test]
    fn capture_bounds_reject_overflow_and_oversized_clients() {
        assert_eq!(pixels(3840, 2160), Some(8294400));
        assert_eq!(pixels(0, 100), None);
        assert_eq!(pixels(8000, 6000), None);
        assert_eq!(pixels(i32::MAX, 32), None);
    }

    #[test]
    fn clipboard_image_is_a_self_contained_upright_opaque_crop() {
        // 4×3 的整窗，裁出右下 2×2。高字节混入透明度，结果须保持不透明。
        let source = (0..12)
            .map(|i| ((i % 2) << 31) | (0x102030 + i))
            .collect::<Vec<u32>>();
        let region = |left, top| Region {
            left,
            top,
            width: 2,
            height: 2,
            marker_x: 0,
            marker_y: 0,
            outside_x: 0,
        };
        let dib = pack(&source, 4, &region(2, 1)).unwrap();
        assert_eq!(dib.len(), 40 + 2 * 2 * 4);
        assert!(dib[40..].chunks(4).all(|pixel| pixel[3] == 0xff));
        let decoder =
            image::codecs::bmp::BmpDecoder::new_without_file_header(std::io::Cursor::new(dib))
                .unwrap();
        let picture = image::DynamicImage::from_decoder(decoder)
            .unwrap()
            .into_rgb8();
        assert_eq!(picture.dimensions(), (2, 2));
        let colors = picture.pixels().map(|p| p.0).collect::<Vec<_>>();
        assert_eq!(colors, [6, 7, 10, 11].map(|i| [0x10, 0x20, 0x30 + i as u8]));
        assert!(pack(&source, 4, &region(3, 1)).is_none());
        assert!(pack(&source, 4, &region(2, 2)).is_none());
    }

    #[test]
    fn wrong_header_blank_or_invalid_capture_cannot_reach_clipboard() {
        assert!(valid_indicator(0x8cd63d, 0x171717, 0x3dd68c));
        assert!(!valid_indicator(0x3dd68c, 0x171717, 0x3dd68c));
        assert!(!valid_indicator(0x8cd63d, 0x8cd63d, 0x3dd68c));
        assert!(!valid_indicator(0, 0, 0x3dd68c));
        assert!(!valid_indicator(CLR_INVALID, 0, 0xffffff));
    }
}
