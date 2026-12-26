//! 复制完整统计长图。滚动区外的卡片不会绘制，主窗口里截不到，
//! 因此在用户看不到的临时窗口中按内容高度画完整块面板，再从该窗口取图。
use super::*;
use crate::{platform::file_clipboard, workspace::Page};
use gpui::{AsyncApp, Pixels, Size, WeakEntity, WindowHandle, WindowKind, WindowOptions};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::{
            Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute},
            Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
                DIB_RGB_COLORS, DeleteDC, GdiFlush, HBITMAP, HDC, RDW_INVALIDATE, RDW_UPDATENOW,
                RedrawWindow, SelectObject,
            },
        },
        UI::WindowsAndMessaging::{
            GetClientRect, GetWindowRect, HWND_BOTTOM, PW_RENDERFULLCONTENT, SWP_NOACTIVATE,
            SWP_NOSENDCHANGING, SWP_SHOWWINDOW, SetWindowPos,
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
const MAX_SIDE: i32 = 16384; // Direct3D 11 的纹理边长上限。
const TAIL: i32 = 16; // 内容下方校验带的高度，物理像素，不进入成图。
const TAIL_COLOR: u32 = 0xff00ff;
const TIMEOUT: Duration = Duration::from_secs(3);
/// 面板右侧比左侧多留 12px 给滚动条，长图没有滚动条，去掉后卡片宽度不变。
const SCROLL_GUTTER: f32 = 12.;

impl Workspace {
    pub(super) fn with_stats_screenshot(
        &self,
        body: Div,
        header: Div,
        theme: Theme,
        cx: &Context<Self>,
    ) -> (Div, Div) {
        let width = Rc::new(Cell::new(px(0.)));
        let measured = width.clone();
        let body = body.on_children_prepainted(move |children, _, _| {
            measured.set(children.first().map_or(px(0.), |title| title.size.width));
        });
        let button = header_button("stats-screenshot", camera(theme.sub), theme)
            .tooltip(theme.tip(self.t("复制完整统计长图", "Copy full statistics as image")))
            .on_click(cx.listener(move |ui, _, window, cx| {
                if ui.page == Page::Desk
                    && ui.is_stats_open()
                    && ui.preferences.side_view == SideView::Stats
                {
                    ui.copy_stats_image(width.get() - px(SCROLL_GUTTER), window, cx);
                }
            }));
        (body, header.child(button))
    }

    fn copy_stats_image(&mut self, width: Pixels, window: &Window, cx: &mut Context<Self>) {
        if width <= px(0.) || std::mem::replace(&mut self.preferences.copying_stats, true) {
            return;
        }
        let main = window.window_handle();
        cx.spawn(async move |ui, cx| {
            let result = match draw(ui.clone(), main, width, cx).await {
                // 取图和校验都成功后才打开剪贴板。
                Ok(image) => main
                    .update(cx, |_, window, _| {
                        let owner = native(window).ok_or(Failure::Clipboard)?;
                        file_clipboard::publish_image(owner.0, &image)
                            .map_err(|_| Failure::Clipboard)
                    })
                    .unwrap_or(Err(Failure::Clipboard)),
                Err(failure) => Err(failure),
            };
            let _ = ui.update(cx, |ui, cx| {
                ui.preferences.copying_stats = false;
                let message = match result {
                    Ok(()) => ui.t("统计长图已复制", "Statistics image copied"),
                    Err(Failure::TooLarge) => ui.t(
                        "统计长图过大，请隐藏部分卡片后重试",
                        "Statistics image is too large. Hide some cards and try again.",
                    ),
                    Err(Failure::Capture) => ui.t(
                        "无法生成统计长图，请重试",
                        "Couldn't create the statistics image. Try again.",
                    ),
                    Err(Failure::Clipboard) => ui.t(
                        "无法写入剪贴板，请重试",
                        "Couldn't write to the clipboard. Try again.",
                    ),
                };
                ui.show(message, cx);
            });
        })
        .detach();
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

#[derive(Debug, PartialEq)]
enum Failure {
    TooLarge,
    Capture,
    Clipboard,
}

/// 临时窗口的根视图：标题、全部卡片，下方用校验带填满余下高度。
struct Snapshot {
    workspace: WeakEntity<Workspace>,
    height: Rc<Cell<Pixels>>,
}

impl Render for Snapshot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let height = self.height.clone();
        self.workspace
            .update(cx, |ui, cx| {
                let base = ui.side_theme();
                let theme = ui.skinned(base);
                ui.root(base, window)
                    .on_children_prepainted(move |children, _, _| {
                        height.set(children.first().map_or(px(0.), |panel| panel.size.height));
                    })
                    .child(
                        col()
                            .flex_none()
                            .w_full()
                            .child(ui.metrics_header(SideView::Stats, theme))
                            .child(col().flex_none().p(px(8.)).child(ui.side_cards(
                                SideView::Stats,
                                theme,
                                cx,
                            ))),
                    )
                    .child(gpui::div().flex_1().bg(rgb(TAIL_COLOR)))
                    // 真实光标可能正好落在窗口范围内，不能让卡片进入悬停状态。
                    .child(gpui::div().absolute().inset_0().occlude())
            })
            .unwrap_or_else(|_| col())
    }
}

fn native(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as _)),
        _ => None,
    }
}

async fn draw(
    workspace: WeakEntity<Workspace>,
    main: gpui::AnyWindowHandle,
    width: Pixels,
    cx: &mut AsyncApp,
) -> Result<Vec<u8>, Failure> {
    let height = Rc::new(Cell::new(px(0.)));
    let measured = height.clone();
    let owner = main
        .update(cx, |_, window, _| native(window))
        .ok()
        .flatten()
        .ok_or(Failure::Capture)?;
    let options = WindowOptions {
        titlebar: None,
        focus: false,
        show: false, // GPUI 显示窗口时会激活并移回屏幕内，改由 place 显示。
        kind: WindowKind::PopUp,
        inactive_frame_interval: None,
        low_power_frame_interval: None,
        thermal_frame_interval: None,
        ..Default::default()
    };
    let opened = cx.update(|cx| {
        cx.open_window(options, move |_, cx| {
            cx.new(|_| Snapshot {
                workspace,
                height: measured,
            })
        })
    });
    let snapshot = opened.await.map_err(|_| Failure::Capture)?;
    let image = capture(snapshot, owner, &height, width, cx).await;
    let _ = snapshot.update(cx, |_, window, _| window.remove_window());
    image
}

async fn capture(
    snapshot: WindowHandle<Snapshot>,
    owner: HWND,
    height: &Cell<Pixels>,
    width: Pixels,
    cx: &mut AsyncApp,
) -> Result<Vec<u8>, Failure> {
    let inspect = |cx: &mut AsyncApp| {
        snapshot
            .update(cx, |_, window, _| {
                native(window).map(|hwnd| (hwnd, window.scale_factor()))
            })
            .ok()
            .flatten()
            .ok_or(Failure::Capture)
    };
    let (hwnd, _) = inspect(cx)?;
    // 先隐身再显示，全程不会出现在屏幕、任务栏和 Alt+Tab 中。
    let cloaked = 1i32;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            (&raw const cloaked).cast(),
            size_of_val(&cloaked) as u32,
        )
    }
    .map_err(|_| Failure::Capture)?;
    let started = Instant::now();
    while started.elapsed() < TIMEOUT {
        let (_, scale) = inspect(cx)?;
        let layout = Layout::new(width, height.get(), scale)?;
        // 以下调用会同步派发窗口消息，不能放在 App 的借用内。
        if client(hwnd) != Some(layout.client) {
            place(hwnd, owner, layout.client)?;
        } else if let Some(image) = print(hwnd, &layout) {
            return Ok(image);
        }
        unsafe {
            let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
        }
        cx.background_executor()
            .timer(Duration::from_millis(16))
            .await;
    }
    Err(Failure::Capture)
}

fn client(hwnd: HWND) -> Option<Size<i32>> {
    let mut rect = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rect) }.ok()?;
    Some(gpui::size(rect.right, rect.bottom))
}

/// 与主窗口左上角对齐以沿用其缩放比例，置于最底层。
/// 高度常超过屏幕，SWP_NOSENDCHANGING 跳过系统对窗口尺寸的限制。
fn place(hwnd: HWND, owner: HWND, size: Size<i32>) -> Result<(), Failure> {
    let (mut frame, mut origin) = (RECT::default(), RECT::default());
    let inner = client(hwnd).ok_or(Failure::Capture)?;
    unsafe {
        GetWindowRect(hwnd, &mut frame)
            .and_then(|_| GetWindowRect(owner, &mut origin))
            .and_then(|_| {
                SetWindowPos(
                    hwnd,
                    Some(HWND_BOTTOM),
                    origin.left,
                    origin.top,
                    size.width + frame.right - frame.left - inner.width,
                    size.height + frame.bottom - frame.top - inner.height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOSENDCHANGING,
                )
            })
            .map_err(|_| Failure::Capture)
    }
}

/// 临时窗口的客户区，以及其中属于成图的行数。
#[derive(Debug, PartialEq)]
struct Layout {
    client: Size<i32>,
    rows: i32,
    tail: i32,
}

impl Layout {
    fn new(width: Pixels, height: Pixels, scale: f32) -> Result<Self, Failure> {
        let (width, height) = (f32::from(width) * scale, f32::from(height) * scale);
        if !(width >= 1. && height >= 1.) {
            return Err(Failure::Capture);
        }
        // 浮点转整数会饱和，超大值留给下面的上限判断。
        let (width, tail) = (width.round() as i32, height.ceil() as i32);
        if width > MAX_SIDE
            || tail > MAX_SIDE - TAIL
            || width.saturating_mul(tail + TAIL) > MAX_PIXELS
        {
            return Err(Failure::TooLarge);
        }
        Ok(Self {
            client: gpui::size(width, tail + TAIL),
            rows: height.floor() as i32,
            tail,
        })
    }

    /// 校验带紧接内容且铺到窗口底部，才说明当前高度的整帧已经画完。
    /// 调整高度后可能先取到旧帧，或只画了一部分的帧。
    fn complete(&self, source: &[u32]) -> bool {
        let stride = self.client.width as usize;
        let is_tail = |row: i32| {
            let start = row as usize * stride;
            [start, start + stride / 2, start + stride - 1]
                .into_iter()
                .all(|at| source.get(at).is_some_and(|pixel| near(*pixel, TAIL_COLOR)))
        };
        // 小数高度的交界行会混色，跳过一行。
        is_tail(self.tail + 1) && is_tail(self.client.height - 1) && !is_tail(self.rows - 1)
    }
}

fn near(pixel: u32, expected: u32) -> bool {
    let ([b, g, r, _], [blue, green, red, _]) = (pixel.to_le_bytes(), expected.to_le_bytes());
    r.abs_diff(red) <= 12 && g.abs_diff(green) <= 12 && b.abs_diff(blue) <= 12
}

fn dib(size: Size<i32>) -> Option<(Owned<HBITMAP>, *mut u32)> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size.width,
            biHeight: -size.height,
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

fn print(hwnd: HWND, layout: &Layout) -> Option<Vec<u8>> {
    let (bitmap, source) = dib(layout.client)?;
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let previous = SelectObject(dc, (*bitmap).into());
        let ok = !previous.is_invalid()
            && PrintWindow(hwnd, dc, PW_CLIENTONLY | PW_RENDERFULLCONTENT) != 0
            && GdiFlush().as_bool();
        let restored = !previous.is_invalid() && !SelectObject(dc, previous).is_invalid();
        let released = DeleteDC(dc).as_bool();
        if !(ok && restored && released) {
            return None;
        }
        // bitmap 存活期间 source 指向整个客户区，GdiFlush 后不再有 GDI 写入。
        let area = layout.client.width as usize * layout.client.height as usize;
        let source = std::slice::from_raw_parts(source, area);
        layout
            .complete(source)
            .then(|| pack(source, layout.client.width, layout.rows))?
    }
}

// 从自顶向下的像素取前 rows 行，打包为 CF_DIB。行序用自底向上，部分程序不认负高度。
fn pack(source: &[u32], width: i32, rows: i32) -> Option<Vec<u8>> {
    let area = width as usize * rows as usize;
    let mut dib = Vec::with_capacity(size_of::<BITMAPINFOHEADER>() + area * 4);
    for field in [
        size_of::<BITMAPINFOHEADER>() as u32,
        width as u32,
        rows as u32,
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
    for row in source.get(..area)?.chunks_exact(width as usize).rev() {
        for pixel in row {
            // BI_RGB 的高字节未定义，仍有程序把它当透明度，统一写成不透明。
            dib.extend((pixel | 0xff00_0000).to_le_bytes());
        }
    }
    Some(dib)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_keeps_only_whole_content_rows_at_fractional_dpi() {
        let layout = Layout::new(px(256.), px(1000.3), 1.25).unwrap();
        assert_eq!(layout.client, gpui::size(320, 1251 + TAIL));
        assert_eq!((layout.rows, layout.tail), (1250, 1251));
    }

    #[test]
    fn layout_rejects_empty_and_oversized_panels() {
        let layout = |width, height, scale| Layout::new(px(width), px(height), scale);
        for (width, height, scale) in [(0., 100., 1.), (100., 0., 1.), (100., 100., f32::NAN)] {
            assert_eq!(layout(width, height, scale), Err(Failure::Capture));
        }
        assert!(layout(256., 8000., 2.).is_ok());
        for (width, height, scale) in [(256., 8200., 2.), (2000., 9000., 1.), (1e9, 1e9, 2.)] {
            assert_eq!(layout(width, height, scale), Err(Failure::TooLarge));
        }
    }

    #[test]
    fn stale_partial_and_blank_frames_are_not_complete() {
        let layout = Layout::new(px(8.), px(20.), 1.).unwrap();
        // 前 content 行为内容，到 end 行为校验带，其余没有绘制。
        let frame = |content: usize, end: usize| {
            (0..layout.client.height as usize)
                .flat_map(|row| {
                    let color = match row {
                        _ if row < content => 0x171717,
                        _ if row < end => 0xff000000 | TAIL_COLOR,
                        _ => 0,
                    };
                    [color; 8]
                })
                .collect::<Vec<u32>>()
        };
        let end = layout.client.height as usize;
        assert!(layout.complete(&frame(20, end)));
        assert!(!layout.complete(&frame(12, end)), "内容变高前的旧帧");
        assert!(!layout.complete(&frame(26, end)), "内容变矮前的旧帧");
        assert!(!layout.complete(&frame(20, end - 2)), "窗口增高前的旧帧");
        assert!(!layout.complete(&frame(0, 0)));
        assert!(!layout.complete(&[]));
    }

    #[test]
    fn clipboard_image_is_a_self_contained_upright_opaque_crop() {
        // 2×3 的窗口，裁掉最后一行。高字节混入透明度，结果须保持不透明。
        let source = (0..6)
            .map(|i| ((i % 2) << 31) | (0x102030 + i))
            .collect::<Vec<u32>>();
        let dib = pack(&source, 2, 2).unwrap();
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
        assert_eq!(colors, [0, 1, 2, 3].map(|i| [0x10, 0x20, 0x30 + i as u8]));
        assert!(pack(&source, 2, 4).is_none());
    }
}
