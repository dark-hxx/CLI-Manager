//! 对话里的图片：消息与步骤里的缩略图、输入框里的小胶囊与它的小卡，以及点开后的大图。
//! 解码在后台做；缩略图只留最近用到的，大图关掉就释放。
use super::{
    View,
    composer::{Kind, Pill},
};
use crate::{
    cli::picture::{Origin, Picture},
    input,
    settings::mix,
    style::*,
    workspace::Workspace,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use gpui::{
    Anchor, AnyElement, App, Asset, Bounds, Context, Deferred, Div, Entity, FontWeight, Global,
    ImageCacheError, KeyDownEvent, MouseButton, ObjectFit, Pixels, RenderImage, Size, Stateful,
    Window, anchored, deferred, div, img, point, prelude::*, px, rgb, rgba,
};
use image::{DynamicImage, Frame, RgbaImage, imageops};
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

/// 缩略图的大小，按两倍像素解码。
const TILE: (f32, f32) = (240., 160.);
const DPR: u32 = 2;
/// 小卡里的图片最大多宽、多高。
const CARD: (f32, f32) = (278., 190.);
/// 大图最长边。
const EDGE: u32 = 2560;
/// 贴上来的文字，小卡里最多预览的行数与字节数；不超过这么长的才能展开成文字。
const EXCERPT: (usize, usize) = (120, 8 * 1024);
const EDITABLE: usize = 64 * 1024;
/// 留在内存里的缩略图数量，每张约 0.6 MB。
const KEPT: usize = 48;

type Loaded = Result<Arc<RenderImage>, ImageCacheError>;

struct Thumbnail;
struct Whole;

/// 小卡里的图片。
struct Preview;

/// 点开的小胶囊，与它在窗口里的位置。
pub(super) struct Card {
    token: String,
    at: Bounds<Pixels>,
    origin: Option<Origin>,
}

/// 最近显示过的缩略图，新的在后。
#[derive(Default)]
struct Shelf(VecDeque<Origin>);
impl Global for Shelf {}

/// 正在看的大图。
pub(crate) struct Viewing {
    pictures: Vec<Picture>,
    at: usize,
}

fn decode(origin: &Origin) -> Result<DynamicImage, &'static str> {
    match origin {
        Origin::Data { base64, .. } => {
            let bytes = STANDARD.decode(&**base64).map_err(|_| "invalid base64")?;
            input::decode_picture(&bytes)
        }
        Origin::Bytes { bytes, .. } => input::decode_picture(bytes),
        Origin::File(path) => input::load_image(path),
        Origin::Gone => Err("not in the log"),
    }
}

/// GPUI 要的是没有预乘的 BGRA。
fn ready(image: Result<RgbaImage, &'static str>) -> Loaded {
    let mut image = image.map_err(|e| ImageCacheError::Other(Arc::new(anyhow::anyhow!(e))))?;
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new([Frame::new(image)])))
}

/// 裁成统一的比例；比格子小的不放大，居中放在透明底上。
fn tile(image: &DynamicImage) -> RgbaImage {
    let (w, h) = (TILE.0 as u32, TILE.1 as u32);
    let (full_w, full_h) = (w * DPR, h * DPR);
    if image.width() <= w && image.height() <= h {
        let (small_w, small_h) = (image.width() * DPR, image.height() * DPR);
        let small = image.resize_exact(small_w, small_h, imageops::FilterType::Triangle);
        let mut out = RgbaImage::new(full_w, full_h);
        let (x, y) = ((full_w - small_w) / 2, (full_h - small_h) / 2);
        imageops::replace(&mut out, &small.into_rgba8(), x.into(), y.into());
        return out;
    }
    let (iw, ih) = (u64::from(image.width()), u64::from(image.height()));
    let (cw, ch) = if iw * u64::from(h) > ih * u64::from(w) {
        ((ih * u64::from(w) / u64::from(h)).max(1) as u32, ih as u32)
    } else {
        (iw as u32, (iw * u64::from(h) / u64::from(w)).max(1) as u32)
    };
    // 竖长的截图从顶部取，那里通常有标题。
    let part = image.crop_imm((image.width() - cw) / 2, 0, cw, ch);
    part.thumbnail_exact(full_w, full_h).into_rgba8()
}

impl Asset for Thumbnail {
    type Source = Origin;
    type Output = Loaded;
    #[expect(
        clippy::manual_async_fn,
        reason = "GPUI 的 'static future 不能捕获 &mut App"
    )]
    fn load(origin: Origin, _: &mut App) -> impl Future<Output = Loaded> + Send + 'static {
        async move { ready(decode(&origin).map(|image| tile(&image))) }
    }
}

impl Asset for Whole {
    type Source = Origin;
    type Output = Loaded;
    #[expect(
        clippy::manual_async_fn,
        reason = "GPUI 的 'static future 不能捕获 &mut App"
    )]
    fn load(origin: Origin, _: &mut App) -> impl Future<Output = Loaded> + Send + 'static {
        async move {
            ready(decode(&origin).map(|image| {
                if image.width().max(image.height()) > EDGE {
                    image.thumbnail(EDGE, EDGE).into_rgba8()
                } else {
                    image.into_rgba8()
                }
            }))
        }
    }
}

impl Asset for Preview {
    type Source = Origin;
    type Output = Loaded;
    #[expect(
        clippy::manual_async_fn,
        reason = "GPUI 的 'static future 不能捕获 &mut App"
    )]
    fn load(origin: Origin, _: &mut App) -> impl Future<Output = Loaded> + Send + 'static {
        async move {
            let (w, h) = (CARD.0 as u32 * DPR, CARD.1 as u32 * DPR);
            ready(decode(&origin).map(|image| {
                if image.width() > w || image.height() > h {
                    image.thumbnail(w, h).into_rgba8()
                } else {
                    image.into_rgba8()
                }
            }))
        }
    }
}

/// 照图片自己的比例，四周不留灰边；小图不放大。
#[derive(IntoElement)]
struct Fitted {
    origin: Origin,
    missing: &'static str,
    p: Theme,
}

impl RenderOnce for Fitted {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        match window.use_asset::<Preview>(&self.origin, cx) {
            Some(Ok(image)) => {
                let natural = image.size(0);
                let (w, h) = (
                    i32::from(natural.width).max(1) as f32,
                    i32::from(natural.height).max(1) as f32,
                );
                let fit = (CARD.0 / w).min(CARD.1 / h).min(1.);
                let picture = img(image).w(px(w * fit)).h(px(h * fit));
                row().justify_center().child(picture)
            }
            Some(Err(_)) => row().h(px(90.)).child(blank(self.missing, self.p)),
            None => row().w(px(CARD.0)).h(px(120.)),
        }
    }
}

fn forget_card(card: &Card, cx: &mut App) {
    if let Some(origin) = &card.origin {
        forget::<Preview>(origin, None, cx);
    }
}

fn view_dismissed(view: Option<&mut View>, token: String) {
    if let Some(view) = view {
        view.dismissed = Some((token, Instant::now()));
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0 => String::new(),
        1..1_048_576 => format!("{:.1} KB", bytes as f64 / 1024.),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
}

/// 输入框里的一颗小胶囊，盖在占位上面。位置要等文字排好版才知道，所以在预绘制时才建。
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_pill(
    id: u64,
    pill: Pill,
    place: Bounds<Pixels>,
    selected: bool,
    ui: &Entity<Workspace>,
    p: Theme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let ui = ui.downgrade();
    let lead = match &pill.picture {
        Some(picture) => {
            let origin = picture.origin.clone();
            div()
                .flex_none()
                .size(px(16.))
                .rounded(px(4.))
                .overflow_hidden()
                .bg(rgb(p.bg))
                .child(
                    img(move |window: &mut Window, cx: &mut App| thumbnail(&origin, window, cx))
                        .size_full()
                        .rounded(px(4.))
                        .object_fit(ObjectFit::Cover)
                        .with_fallback(move || icon("Image", 13., p.muted).into_any_element()),
                )
                .into_any_element()
        }
        None => {
            let glyph = match pill.kind {
                Kind::Folder => FOLDER,
                Kind::Paste => PASTE,
                Kind::File | Kind::Picture(_) => FILE,
            };
            icon(glyph, 13., p.muted).into_any_element()
        }
    };
    let open = Card {
        token: pill.token.clone(),
        at: place,
        origin: pill.picture.as_ref().map(|picture| picture.origin.clone()),
    };
    let open = RefCell::new(Some(open));
    let name = pill.picture.as_ref().map_or("", |picture| &picture.name);
    let tip = if name.is_empty() {
        pill.label.clone()
    } else {
        name.to_owned()
    };
    let chip_h = (place.size.height - px(3.)).max(px(20.));
    let mut chip = row()
        .id(("chat-pill", pill.range.start))
        .h(chip_h)
        .w(place.size.width)
        .pl(px(if pill.picture.is_some() { 2. } else { 5. }))
        .pr(px(4.))
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .cursor_pointer()
        .map(|el| {
            if selected {
                el.bg(rgb(mix(p.panel, p.primary, 24)))
                    .border_color(rgb(mix(p.panel, p.primary, 58)))
            } else {
                el.bg(rgb(mix(p.panel, p.text, 8)))
                    .border_color(rgb(mix(p.panel, p.text, 20)))
                    .hover(move |s| s.bg(rgb(mix(p.panel, p.text, 14))))
            }
        })
        .tooltip(p.tip(tip))
        .child(lead)
        .child(
            text(pill.label, 12.5, if selected { p.text } else { p.sub })
                .min_w_0()
                .truncate(),
        )
        // 不让输入框把它当成点选文字。
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            let Some(card) = open.take() else { return };
            let _ = ui.update(cx, |ui, cx| {
                window.focus(&ui.focus, cx);
                ui.focus_tab(id, cx);
                ui.chat_open_card(id, card, cx);
            });
        })
        .into_any_element();
    let down = (place.size.height - chip_h) / 2.;
    let origin = point(place.left(), place.top() + down);
    let room = gpui::size(place.size.width.into(), chip_h.into());
    chip.prepaint_as_root(origin, room, window, cx);
    chip
}

fn forget<A: Asset<Source = Origin, Output = Loaded>>(
    origin: &Origin,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    if let Some(Ok(image)) = cx.fetch_asset::<A>(origin) {
        cx.drop_image(image, window);
    }
    cx.remove_asset::<A>(origin);
}

fn thumbnail(origin: &Origin, window: &mut Window, cx: &mut App) -> Option<Loaded> {
    let shelf = cx.default_global::<Shelf>();
    if shelf.0.back() != Some(origin) {
        shelf.0.retain(|known| known != origin);
        shelf.0.push_back(origin.clone());
    }
    let old = (shelf.0.len() > KEPT)
        .then(|| shelf.0.pop_front())
        .flatten();
    if let Some(old) = old {
        forget::<Thumbnail>(&old, Some(window), cx);
    }
    window.use_asset::<Thumbnail>(origin, cx)
}

/// 读不出来时的样子：图标与文件名。
fn blank(name: &str, p: Theme) -> AnyElement {
    col()
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .px(px(8.))
        .child(icon("ScanLine", 16., p.muted))
        .child(text(name.to_owned(), 11., p.muted).max_w_full().truncate())
        .into_any_element()
}

impl Workspace {
    fn resolve_origin(&self, origin: &Origin, tab_id: Option<u64>, cx: &Context<Self>) -> Origin {
        let Origin::File(path) = origin else {
            return origin.clone();
        };
        let Some(meta) = tab_id
            .or_else(|| self.active())
            .and_then(|id| self.tab(id))
            .and_then(|t| t.remote.clone())
        else {
            return origin.clone();
        };
        let ref_key = path.to_string_lossy().into_owned();
        if let Ok(cache) = meta.image_cache.lock() {
            if let Some(bytes) = cache.get(&ref_key) {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut h = DefaultHasher::new();
                ref_key.hash(&mut h);
                return Origin::Bytes {
                    id: h.finish(),
                    bytes,
                };
            }
            if cache.is_pending_or_failed(&ref_key) {
                return Origin::Gone;
            }
        }
        let Ok(mut cache) = meta.image_cache.lock() else {
            return Origin::Gone;
        };
        if !cache.mark_pending(ref_key.clone()) {
            return Origin::Gone;
        }
        drop(cache);
        let Some(host_arc) = self.plugins.shared_host() else {
            if let Ok(mut cache) = meta.image_cache.lock() {
                cache.finish_err(&ref_key);
            }
            return Origin::Gone;
        };
        let key_fallback = ref_key.clone();
        let cache_arc = meta.image_cache.clone();
        let plugin_id = meta.plugin_id.clone();
        let host_id = meta.host_id.clone();
        let remote_project_id = meta.remote_project_id.clone();
        let session_id = meta.session_id.clone();
        let work = cx.background_spawn(async move {
            let bridge = host_arc
                .lock()
                .ok()
                .and_then(|h| h.plugin_bridge(&plugin_id).cloned())?;
            let (stream, _) = bridge
                .open_stream(
                    "telemetry.fetch_transcript_image",
                    serde_json::json!({
                        "hostId": host_id,
                        "remoteProjectId": remote_project_id,
                        "sessionId": session_id,
                        "refKey": ref_key,
                    }),
                    crate::plugins::remote_bridge::BULK_WINDOW,
                    Duration::from_secs(15),
                )
                .ok()?;
            let mut out = Vec::new();
            while let Ok(item) = stream.recv() {
                match item {
                    crate::plugins::remote_bridge::StreamItem::Data { payload, flags } => {
                        if out.len() + payload.len() > crate::remote::REMOTE_IMAGE_MAX_BYTES {
                            return None;
                        }
                        out.extend_from_slice(&payload);
                        if flags & crate::plugins::remote_bridge::FLAG_END_STREAM != 0 {
                            break;
                        }
                    }
                    crate::plugins::remote_bridge::StreamItem::Closed(_) => break,
                }
            }
            Some((ref_key, out))
        });
        cx.spawn(async move |view, cx| {
            let res = work.await;
            if let Ok(mut cache) = cache_arc.lock() {
                match res {
                    Some((k, bytes)) => {
                        let _ = cache.finish_ok(k, bytes);
                    }
                    None => cache.finish_err(&key_fallback),
                }
            }
            let _ = view.update(cx, |_, cx| cx.notify());
        })
        .detach();
        Origin::Gone
    }

    fn chat_tile(
        &self,
        id: (&'static str, usize),
        pictures: &[Picture],
        at: usize,
        (w, h): (f32, f32),
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let picture = &pictures[at];
        let (origin, name) = (
            self.resolve_origin(&picture.origin, None, cx),
            picture.name.clone(),
        );
        let missing = if name.is_empty() {
            self.t("图片无法显示", "Image unavailable").to_owned()
        } else {
            name.clone()
        };
        let all = pictures.to_vec();
        let tip = if name.is_empty() {
            self.t("点击看大图", "Click to enlarge").to_owned()
        } else {
            name
        };
        div()
            .id(id)
            .flex_none()
            .w(px(w))
            .h(px(h))
            .overflow_hidden()
            .rounded(px(9.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(mix(p.bg, p.text, 5)))
            .cursor_pointer()
            .hover(move |s| s.border_color(rgb(p.accent)))
            .tooltip(p.tip(tip))
            .child(
                img(move |window: &mut Window, cx: &mut App| thumbnail(&origin, window, cx))
                    .size_full()
                    .rounded(px(8.))
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(move || blank(&missing, p)),
            )
            .on_click(cx.listener(move |ui, _, _, cx| {
                cx.stop_propagation();
                ui.view_pictures(all.clone(), at, cx);
            }))
    }

    /// 消息或步骤里的图片。只有一张时放大一些。
    pub(super) fn chat_gallery(
        &self,
        id: &'static str,
        key: u64,
        pictures: &[Picture],
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let scale = if pictures.len() == 1 { 1. } else { 0.62 };
        let size = (TILE.0 * scale, TILE.1 * scale);
        // 一条消息里的图片不到 100 张，编号不会重复。
        let tiles = (0..pictures.len())
            .map(|at| self.chat_tile((id, key as usize * 100 + at), pictures, at, size, p, cx));
        (!pictures.is_empty()).then(|| row().flex_wrap().gap(px(8.)).max_w_full().children(tiles))
    }

    /// 点开小胶囊后的小卡：图片大一点的样子、名称与大小，以及「看大图」「移除」。
    pub(super) fn chat_card(
        &self,
        id: u64,
        view: &View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Deferred> {
        let card = view.card.as_ref()?;
        let pills = view
            .composer
            .pills(view.composer.text(), self.picture_word());
        let pill = pills.into_iter().find(|pill| pill.token == card.token)?;
        let entry = |name: &'static str, glyph: &'static str, label: &'static str| {
            row()
                .id(name)
                .w_full()
                .h(px(30.))
                .px(px(10.))
                .gap(px(9.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(mix(p.panel, p.text, 7))))
                .child(icon(glyph, 14., p.muted))
                .child(text(label, 12.5, p.text))
        };
        let note = size(pill.size);
        let picture = pill.picture.clone();
        let frame = picture.clone().map(|picture| {
            let origin = picture.origin.clone();
            div()
                .id("chat-card-image")
                .rounded(px(8.))
                .overflow_hidden()
                .bg(rgb(mix(p.panel, p.text, 5)))
                .cursor_pointer()
                .tooltip(p.tip(self.t("点击看大图", "Click to enlarge")))
                .child(Fitted {
                    origin: self.resolve_origin(&origin, Some(id), cx),
                    missing: self.t("图片无法显示", "Image unavailable"),
                    p,
                })
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.chat_close_card(id, cx);
                    ui.view_pictures(vec![picture.clone()], 0, cx);
                }))
        });
        let pasted = view.composer.pasted(&pill.token);
        let excerpt = pasted.map(|body| {
            div()
                .id("chat-card-text")
                .w_full()
                .max_h(px(CARD.1 + 70.))
                .overflow_y_scroll()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(rgb(mix(p.panel, p.text, 5)))
                .font_family(self.prefs.appearance.mono_font().to_owned())
                .text_size(gpui::rems(11.5 / 16.))
                .line_height(gpui::rems(17. / 16.))
                .text_color(rgb(p.sub))
                .whitespace_normal()
                .child(self.chat_excerpt(body))
        });
        // 展开后就是普通文字：太长会卡，开头是「!」的会被当成命令。
        let editable = pasted
            .is_some_and(|body| body.len() <= EDITABLE && !body.trim_start().starts_with('!'));
        let token = pill.token.clone();
        let panel =
            p.floating_menu("chat-card")
                .min_w(px(168.))
                .map(|el| match excerpt {
                    Some(_) => el.w(px(460.)),
                    None => el.max_w(px(CARD.0 + 14.)),
                })
                .p(px(6.))
                .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                    if let Some(view) = ui.chat_mut(id)
                        && let Some(card) = view.card.take()
                    {
                        forget_card(&card, cx);
                        // 点的若是同一颗小胶囊，紧接着的点击不再打开。
                        view_dismissed(ui.chat_mut(id), card.token);
                        cx.notify();
                    }
                }))
                .children(frame)
                .children(excerpt)
                .child(
                    col()
                        .px(px(10.))
                        .py(px(6.))
                        .gap(px(1.))
                        .child(
                            text(pill.label.clone(), 12.5, p.text)
                                .truncate()
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .when(!note.is_empty(), |el| el.child(text(note, 11., p.muted))),
                )
                .when_some(picture, |el, picture| {
                    el.child(
                        entry("chat-card-view", "Eye", self.t("看大图", "View full size"))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.chat_close_card(id, cx);
                                ui.view_pictures(vec![picture.clone()], 0, cx);
                            })),
                    )
                })
                .when(editable, |el| {
                    let label = self.t("展开成文字", "Turn into editable text");
                    el.child(entry("chat-card-unfold", PEN, label).on_click(cx.listener(
                        move |ui, _, _, cx| {
                            ui.chat_close_card(id, cx);
                            if let Some(view) = ui.chat_mut(id) {
                                view.composer.unfold(&token);
                            }
                            cx.notify();
                        },
                    )))
                })
                .child(
                    entry("chat-card-remove", CROSS, self.t("移除", "Remove")).on_click(
                        cx.listener(move |ui, _, _, cx| {
                            ui.chat_close_card(id, cx);
                            if let Some(view) = ui.chat_mut(id) {
                                view.composer.detach(&pill.token);
                            }
                            cx.notify();
                        }),
                    ),
                );
        Some(
            deferred(
                anchored()
                    .position(point(card.at.left(), card.at.top() - px(6.)))
                    .anchor(Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .with_priority(3),
        )
    }

    /// 小卡里只预览开头。
    fn chat_excerpt(&self, body: &str) -> String {
        let mut out: String = body.lines().take(EXCERPT.0).collect::<Vec<_>>().join("\n");
        out.truncate(out.floor_char_boundary(EXCERPT.1));
        if out.len() < body.len() {
            out.push_str(self.t(
                "\n…（只预览开头，发送的是全部内容）",
                "\n… (preview only; everything will be sent)",
            ));
        }
        out
    }

    pub(super) fn chat_close_card(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(card) = self.chat_mut(id).and_then(|view| view.card.take()) else {
            return false;
        };
        forget_card(&card, cx);
        cx.notify();
        true
    }

    fn chat_open_card(&mut self, id: u64, card: Card, cx: &mut Context<Self>) {
        self.chat_close_card(id, cx);
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        let again = view.dismissed.take().is_some_and(|(token, at)| {
            token == card.token && at.elapsed() < Duration::from_millis(400)
        });
        if !again {
            view.card = Some(card);
        }
        cx.notify();
    }

    /// 编辑重发。正文里没有路径的图片重新附上，不然发出去就少了图。
    pub(super) fn chat_again(
        &mut self,
        id: u64,
        body: &str,
        pictures: &[Picture],
        cx: &mut Context<Self>,
    ) {
        let loose: Vec<_> = pictures.iter().filter(|p| !p.written()).cloned().collect();
        let is_remote = self.tab(id).is_some_and(|t| t.is_remote());
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        view.composer
            .restore(crate::cli::picture::without(body, &loose));
        for picture in loose {
            match &picture.origin {
                Origin::File(path) if !is_remote => {
                    if !self.chat_attach(id, path) {
                        self.show(self.chat_attachment_issue(id), cx);
                    }
                }
                Origin::File(_) => {}
                Origin::Data { base64, .. } => {
                    if let Ok(bytes) = STANDARD.decode(&**base64) {
                        self.paste_picture(id, bytes, cx);
                    }
                }
                Origin::Bytes { bytes, .. } => {
                    self.paste_picture(id, bytes.to_vec(), cx);
                }
                Origin::Gone => {}
            }
        }
        cx.notify();
    }

    fn view_pictures(&mut self, pictures: Vec<Picture>, at: usize, cx: &mut Context<Self>) {
        self.close_picture(cx);
        self.viewing = Some(Viewing { pictures, at });
        cx.notify();
    }

    fn close_picture(&mut self, cx: &mut Context<Self>) {
        if let Some(viewing) = self.viewing.take() {
            forget::<Whole>(&viewing.pictures[viewing.at].origin, None, cx);
            cx.notify();
        }
    }

    fn turn_picture(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(viewing) = &mut self.viewing else {
            return;
        };
        let count = viewing.pictures.len();
        if count < 2 {
            return;
        }
        let old = viewing.pictures[viewing.at].origin.clone();
        viewing.at = (viewing.at + if forward { 1 } else { count - 1 }) % count;
        if viewing.pictures[viewing.at].origin != old {
            forget::<Whole>(&old, None, cx);
        }
        cx.notify();
    }

    /// 看大图时按键只用来翻看和关闭。返回 true 表示已处理。
    pub(crate) fn picture_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.viewing.is_none() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "left" | "up" => self.turn_picture(false, cx),
            "right" | "down" => self.turn_picture(true, cx),
            "escape" | "enter" | "space" if !event.is_held => self.close_picture(cx),
            _ => {}
        }
        true
    }

    pub(crate) fn picture_view(
        &self,
        viewport: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let viewing = self.viewing.as_ref()?;
        let picture = &viewing.pictures[viewing.at];
        let origin = self.resolve_origin(&picture.origin, None, cx);
        // 底色固定是暗的，文字与按钮不跟主题。
        let (ink, dim) = (0xf2f2f2, 0xb4b4b4);
        let count = viewing.pictures.len();
        let caption = match (count > 1, picture.name.as_str()) {
            (true, "") => format!("{} / {count}", viewing.at + 1),
            (true, name) => format!("{name} · {} / {count}", viewing.at + 1),
            (false, name) => name.to_owned(),
        };
        let note = |body: &'static str| {
            move || {
                row()
                    .size_full()
                    .justify_center()
                    .child(text(body, 13., dim))
                    .into_any_element()
            }
        };
        let button = |id: &'static str, glyph: &'static str| {
            row()
                .id(id)
                .absolute()
                .size(px(34.))
                .justify_center()
                .rounded_full()
                .bg(rgba(0xffffff1f))
                .hover(|s| s.bg(rgba(0xffffff3d)))
                .cursor_pointer()
                .child(icon(glyph, 16., ink))
        };
        let middle = viewport.height / 2. - px(17.);
        Some(
            col()
                .id("chat-picture")
                .absolute()
                .inset_0()
                .occlude()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .px(px(64.))
                .py(px(40.))
                .bg(rgba(0x000000d1))
                .on_click(cx.listener(|ui, _, _, cx| ui.close_picture(cx)))
                .child(
                    img(move |window: &mut Window, cx: &mut App| {
                        window.use_asset::<Whole>(&origin, cx)
                    })
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .object_fit(ObjectFit::ScaleDown)
                    .with_loading(note(self.t("正在读取图片…", "Loading…")))
                    .with_fallback(note(self.t(
                        "图片已经不在，或无法读取",
                        "This image is gone or cannot be read",
                    ))),
                )
                .when(!caption.is_empty(), |el| {
                    el.child(text(caption, 12., dim).flex_none().max_w_full().truncate())
                })
                .when(count > 1, |el| {
                    el.child(
                        button("chat-picture-back", BACK)
                            .left(px(16.))
                            .top(middle)
                            .on_click(cx.listener(|ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.turn_picture(false, cx);
                            })),
                    )
                    .child(
                        button("chat-picture-next", ARROW)
                            .right(px(16.))
                            .top(middle)
                            .on_click(cx.listener(|ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.turn_picture(true, cx);
                            })),
                    )
                })
                .child(
                    button("chat-picture-close", CROSS)
                        .right(px(16.))
                        .top(px(16.)),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn png(w: u32, h: u32) -> Origin {
        let mut bytes = Vec::new();
        DynamicImage::ImageRgba8(RgbaImage::from_fn(w, h, |_, y| {
            image::Rgba([if y < h / 2 { 200 } else { 10 }, 20, 30, 255])
        }))
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
        let row = serde_json::json!({"image_url": format!("data:image/png;base64,{}", STANDARD.encode(bytes))});
        let mut log = crate::cli::log::Log::default();
        let row = serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user",
            "content":[{"type":"input_image","image_url":row["image_url"]}]}});
        log.read(crate::model::Tool::Codex, "", row.to_string().as_bytes());
        match &log.items[0].body {
            crate::cli::log::Body::Prompt { pictures, .. } => pictures[0].origin.clone(),
            _ => panic!("no prompt"),
        }
    }

    #[test]
    fn thumbnails_share_one_size_and_long_screenshots_start_at_the_top() {
        let small = tile(&decode(&png(20, 10)).unwrap());
        assert_eq!(small.dimensions(), (480, 320));
        // 小图居中，四周透明。
        assert_eq!(small.get_pixel(0, 0).0[3], 0);
        assert_eq!(small.get_pixel(240, 156).0, [200, 20, 30, 255]);
        let tall = tile(&decode(&png(300, 3000)).unwrap());
        assert_eq!(tall.dimensions(), (480, 320));
        assert_eq!(tall.get_pixel(240, 310).0[0], 200);
        assert_eq!(
            tile(&decode(&png(3000, 200)).unwrap()).dimensions(),
            (480, 320)
        );
    }

    #[test]
    fn broken_or_missing_pictures_are_errors_not_panics() {
        assert!(decode(&Origin::Gone).is_err());
        assert!(decode(&Origin::File("/no/such/picture.png".into())).is_err());
        let Origin::Data { id, base64 } = png(2, 2) else {
            panic!("expected inline data");
        };
        let raw = STANDARD.decode(&*base64).unwrap();
        assert!(
            decode(&Origin::Bytes {
                id,
                bytes: raw.into(),
            })
            .is_ok()
        );
        for base64 in ["!!!", "QUJD"] {
            let base64 = base64.into();
            assert!(decode(&Origin::Data { id, base64 }).is_err());
        }
    }
}
