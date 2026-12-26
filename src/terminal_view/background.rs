use crate::{
    style::*,
    workspace::{Tab, Workspace},
};
use gpui::{
    App, Asset, Bounds, Context, Div, ImageCacheError, ObjectFit, PathBuilder, PathPromptOptions,
    Pixels, RenderImage, StyledImage, Window, canvas, img, point, prelude::*, px, rgb, rgba,
};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Weather {
    #[default]
    Off,
    Rain,
    Snow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Backdrop {
    path: Option<PathBuf>,
    opacity: u8,
    contain: bool,
    weather: Weather,
}
impl Default for Backdrop {
    fn default() -> Self {
        Self {
            path: None,
            opacity: 20,
            contain: false,
            weather: Weather::Off,
        }
    }
}
impl Backdrop {
    pub(crate) fn import_image(&mut self, path: PathBuf, opacity: u8, contain: bool) {
        self.path = Some(path);
        self.opacity = opacity.clamp(5, 70);
        self.contain = contain;
    }
    pub(crate) fn empty(&self) -> bool {
        self.path.is_none() && self.weather == Weather::Off
    }
    pub(crate) fn valid(&self) -> bool {
        (5..=70).contains(&self.opacity)
            && self.path.as_deref().is_none_or(crate::local_fs::local_path)
    }
}

// 只解析本地的、有大小及像素上限的图片。窗口间复用 GPUI 异步资产缓存，绘制线程不读盘。
struct Wallpaper;
impl Asset for Wallpaper {
    type Source = PathBuf;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;
    #[expect(
        clippy::manual_async_fn,
        reason = "GPUI 的 'static future 不能捕获 &mut App"
    )]
    fn load(path: PathBuf, _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        async move {
            let bgra = wallpaper_pixels(&path)?;
            Ok(Arc::new(RenderImage::new([image::Frame::new(bgra)])))
        }
    }
}

fn wallpaper_pixels(path: &std::path::Path) -> Result<image::RgbaImage, ImageCacheError> {
    let image = crate::input::load_image(path)
        .map_err(|e| ImageCacheError::Other(Arc::new(anyhow::anyhow!(e))))?;
    let mut bgra = if image.width() > 2560 || image.height() > 1600 {
        image.thumbnail(2560, 1600)
    } else {
        image
    }
    .into_rgba8();
    for pixel in bgra.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(bgra)
}

impl Workspace {
    fn change_wallpaper(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if let Some(old) = self.prefs.appearance.terminal.backdrop.path.as_ref() {
            cx.remove_asset::<Wallpaper>(old);
        }
        self.edit_style(cx, |style| style.backdrop.path = path);
    }

    fn choose_wallpaper(&mut self, cx: &mut Context<Self>) {
        if self.picking || !self.provider_writable(cx) {
            return;
        }
        self.picking = true;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                self.t("选择终端背景图片", "Choose a background image")
                    .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            let selected = match rx.await {
                Ok(Ok(Some(paths))) => {
                    cx.background_executor()
                        .spawn(async move {
                            let path = paths.into_iter().next().ok_or(())?;
                            crate::input::load_image(&path).map_err(|_| ())?;
                            Ok(Some(path))
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err(()),
            };
            let _ = view.update(cx, |ui, cx| {
                ui.picking = false;
                if ui.page == crate::workspace::Page::Settings
                    && ui.section == crate::settings::Section::Terminal
                    && !ui.restoring
                {
                    match selected {
                        Ok(Some(path)) => ui.change_wallpaper(Some(path), cx),
                        Ok(None) => {}
                        Err(()) => ui.show(
                            ui.t(
                                "背景图无法读取：请检查格式、尺寸和本机路径",
                                "Cannot load background. Check format, size and local path.",
                            ),
                            cx,
                        ),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn backdrop_settings(&self, p: Theme, cx: &Context<Self>) -> Div {
        let settings = &self.prefs.appearance.terminal.backdrop;
        let label = settings
            .path
            .as_deref()
            .and_then(|p| p.file_name()?.to_str())
            .unwrap_or_else(|| {
                self.t(
                    "使用本地图片，不复制到项目。",
                    "Local images only. No files copied to the project.",
                )
            });
        let contain = settings.contain;
        let opacity = settings.opacity;
        col()
            .child(
                self.term_row(self.t("终端背景图", "Background image"), label, p)
                    .child(
                        p.button("wallpaper", self.t("选择图片", "Choose image"))
                            .on_click(cx.listener(|ui, _, _, cx| ui.choose_wallpaper(cx))),
                    )
                    .when(settings.path.is_some(), |e| {
                        e.child(
                            p.icon_button("clear-wallpaper", CROSS)
                                .tooltip(p.tip(self.t("移除图片", "Remove image")))
                                .on_click(
                                    cx.listener(|ui, _, _, cx| ui.change_wallpaper(None, cx)),
                                ),
                        )
                    }),
            )
            .when(settings.path.is_some(), |e| {
                e.child(
                    self.term_row(
                        self.t("图片不透明度", "Image opacity"),
                        self.t(
                            "可在标签右键菜单单独隐藏背景。",
                            "Hide this background on a specific tab via its menu.",
                        ),
                        p,
                    )
                    .child(p.icon_button("opacity-minus", MINUS).on_click(cx.listener(
                        move |ui, _, _, cx| {
                            ui.edit_style(cx, |s| {
                                s.backdrop.opacity = opacity.saturating_sub(5).max(5)
                            })
                        },
                    )))
                    .child(text(format!("{opacity}%"), 13., p.text))
                    .child(p.icon_button("opacity-plus", ADD).on_click(cx.listener(
                        move |ui, _, _, cx| {
                            ui.edit_style(cx, |s| s.backdrop.opacity = (opacity + 5).min(70))
                        },
                    )))
                    .child(
                        p.button(
                            "wallpaper-fit",
                            if contain {
                                self.t("适应", "Contain")
                            } else {
                                self.t("填充", "Cover")
                            },
                        )
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.edit_style(cx, |s| s.backdrop.contain = !contain)
                        })),
                    ),
                )
            })
            .child(
                self.term_row(
                    self.t("天气效果", "Weather effects"),
                    self.t(
                        "本地装饰，不读取定位。低内存或窗口失焦时暂停。",
                        "Local visual effect. Pauses in low memory mode or while inactive.",
                    ),
                    p,
                )
                .children(
                    [
                        (Weather::Off, self.t("关闭", "Off")),
                        (Weather::Rain, self.t("雨", "Rain")),
                        (Weather::Snow, self.t("雪", "Snow")),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (weather, name))| {
                        p.button(("weather", i), name)
                            .when(settings.weather == weather, |el| {
                                el.bg(rgb(p.active))
                                    .text_color(rgb(p.accent))
                                    .border_color(rgb(p.accent))
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.edit_style(cx, |s| s.backdrop.weather = weather)
                            }))
                    }),
                ),
            )
    }
    pub(super) fn terminal_backdrop(&self, tab: &Tab, p: Theme) -> Div {
        let settings = &self.prefs.appearance.terminal.backdrop;
        let weather = settings.weather;
        let animated = !self.prefs.appearance.low_memory;
        let pending = tab.preview.animating.clone();
        gpui::div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .when_some(settings.path.clone(), |el, path| {
                el.child(
                    img(move |window: &mut Window, cx: &mut App| {
                        window.use_asset::<Wallpaper>(&path, cx)
                    })
                    .size_full()
                    .object_fit(if settings.contain {
                        ObjectFit::Contain
                    } else {
                        ObjectFit::Cover
                    })
                    .opacity(f32::from(settings.opacity) / 100.),
                )
            })
            .when(weather != Weather::Off, |el| {
                el.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, cx| {
                            let active = animated && window.is_window_active();
                            let elapsed = if active {
                                static ORIGIN: OnceLock<Instant> = OnceLock::new();
                                ORIGIN.get_or_init(Instant::now).elapsed().as_secs_f32()
                            } else {
                                0.
                            };
                            precipitation(bounds, weather, elapsed, p.light_surface(), window);
                            if active && !pending.replace(true) {
                                // 高频终端输出复用同一个待刷新回调，不为每次重绘叠加计时器。
                                let id = window.current_view();
                                cx.spawn(async move |cx| {
                                    cx.background_executor()
                                        .timer(Duration::from_millis(42))
                                        .await;
                                    pending.set(false);
                                    cx.update(|cx| cx.notify(id));
                                })
                                .detach();
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            })
    }
}

fn precipitation(
    bounds: Bounds<Pixels>,
    weather: Weather,
    seconds: f32,
    light: bool,
    window: &mut Window,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let snow = weather == Weather::Snow;
    if width <= 0. || height <= 0. {
        return;
    }
    let count = (width * height / if snow { 14500. } else { 11000. })
        .ceil()
        .min(if snow { 110. } else { 150. }) as usize;
    let mut path = PathBuilder::stroke(px(if snow { 2.1 } else { 1.2 }));
    for i in 0..count {
        let seed = i as f32 + 1.;
        let depth = (seed * 0.754_877_7).fract();
        let (dx, speed, len) = if snow {
            (
                (seconds * 0.3 + seed).sin() * (12. + depth * 16.),
                12. + depth * 30.,
                2.,
            )
        } else {
            (
                -seconds * (35. + depth * 55.),
                130. + depth * 300.,
                9. + depth * 16.,
            )
        };
        let x = (width * (seed * 0.618034).fract() + dx).rem_euclid(width);
        let y = ((height + len) * (seed * 0.41317).fract() + speed * seconds)
            .rem_euclid(height + len)
            - len;
        let start = bounds.origin + point(px(x), px(y));
        path.move_to(start);
        path.line_to(start + point(px(if snow { 0. } else { -len * 0.18 }), px(len)));
    }
    if let Ok(stroke) = path.build() {
        window.paint_path(
            stroke,
            rgba(if light {
                0x38578036
            } else if snow {
                0xc2deff5a
            } else {
                0x88bcec32
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_is_opt_in_and_only_accepts_local_paths() {
        let mut style: Backdrop = serde_json::from_str("{}").unwrap();
        assert!(style.valid() && style.empty());
        style.weather = Weather::Snow;
        assert!(!style.empty());
        let encoded = serde_json::to_string(&style).unwrap();
        assert_eq!(serde_json::from_str::<Backdrop>(&encoded).unwrap(), style);
        style.path = Some("../image.png".into());
        assert!(!style.valid());
        style.path = None;
        style.opacity = 255;
        assert!(!style.valid());
    }

    #[test]
    fn background_reads_local_png_as_bgra_and_rejects_invalid_images() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("本地 图片.png");
        image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 20, 30, 40])).save(&path)?;
        let pixels = wallpaper_pixels(&path).unwrap();
        assert_eq!(pixels.dimensions(), (3, 2));
        assert_eq!(pixels.get_pixel(0, 0).0, [30, 20, 10, 40]);
        std::fs::write(&path, b"invalid")?;
        assert!(wallpaper_pixels(&path).is_err());
        Ok(())
    }
}
