use ab_glyph::Font;
use gpui::{
    App, Asset, Div, IntoElement, ParentElement, RenderImage, RenderOnce, Styled, Window, div, img,
    px,
};
use image::{Frame, RgbaImage};
use ratex_font::FontId;
use ratex_types::{color::Color, display_item::DisplayItem, math_style::MathStyle};
use std::{collections::HashMap, future::Future, sync::Arc};

const MAX_SOURCE_BYTES: usize = 4 * 1024;
const MAX_DISPLAY_ITEMS: usize = 8 * 1024;
const MAX_EDGE: u32 = 4096;
const MAX_PIXELS: u64 = 2 * 1024 * 1024;
const DPR: f32 = 2.0;
const PADDING: f32 = 1.0;
const FONT_DIR: &str = "";

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(super) struct FormulaKey {
    pub source: String,
    pub display: bool,
    pub size: u8,
    pub color: u32,
}

pub(super) struct Formula;

impl Asset for Formula {
    type Source = FormulaKey;
    type Output = Option<(Arc<RenderImage>, f32, f32)>;

    fn load(key: FormulaKey, app: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let _ = app;
        async move { render(&key.source, key.display, f32::from(key.size), key.color) }
    }
}

#[derive(IntoElement)]
struct FormulaView {
    key: FormulaKey,
    fallback: String,
}

impl RenderOnce for FormulaView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        match window.use_asset::<Formula>(&self.key, cx) {
            Some(Some((image, width, height))) => {
                div().child(img(image).w(px(width)).h(px(height)))
            }
            Some(None) | None => div().child(self.fallback),
        }
    }
}

/// Formula asset lookups are asynchronous; until one is ready or if rendering fails,
/// show the original TeX rather than doing parser or image work in the view.
pub(super) fn element(source: String, display: bool, size: u8, color: u32) -> Div {
    let delimiter = if display { "$$" } else { "$" };
    let fallback = format!("{delimiter}{source}{delimiter}");
    div().child(FormulaView {
        fallback,
        key: FormulaKey {
            source,
            display,
            size,
            color,
        },
    })
}

pub(super) fn render(
    source: &str,
    display: bool,
    size: f32,
    color: u32,
) -> Option<(Arc<RenderImage>, f32, f32)> {
    if source.len() > MAX_SOURCE_BYTES || source.trim().is_empty() {
        return None;
    }
    if !size.is_finite() || !(8.0..=64.0).contains(&size) {
        return None;
    }

    let ast = ratex_parser::parse(source).ok()?;
    let layout_options = ratex_layout::LayoutOptions {
        style: if display {
            MathStyle::Display
        } else {
            MathStyle::Text
        },
        color: Color::rgb(
            ((color >> 16) & 0xff) as f32 / 255.0,
            ((color >> 8) & 0xff) as f32 / 255.0,
            (color & 0xff) as f32 / 255.0,
        ),
        ..Default::default()
    };
    let layout = ratex_layout::layout(&ast, &layout_options);
    ratex_layout::validate_layout(&layout).ok()?;
    let mut list = ratex_layout::to_display_list(&layout);
    if list.items.len() > MAX_DISPLAY_ITEMS {
        return None;
    }

    // ratex-render otherwise probes OS CJK/emoji fonts when an outline is absent.
    // Accept only embedded KaTeX outlines so asset loading never reads external files.
    if !has_only_embedded_glyphs(&list.items) {
        return None;
    }
    list.items.retain(|item| match item {
        DisplayItem::GlyphPath {
            font, char_code, ..
        } => !is_whitespace_glyph(font, *char_code),
        _ => true,
    });

    let pixel_width = (list.width as f32 * size * DPR + 2.0 * PADDING * DPR).ceil();
    let pixel_height =
        ((list.height + list.depth) as f32 * size * DPR + 2.0 * PADDING * DPR).ceil();
    if !pixel_width.is_finite()
        || !pixel_height.is_finite()
        || pixel_width < 1.0
        || pixel_height < 1.0
        || pixel_width > MAX_EDGE as f32
        || pixel_height > MAX_EDGE as f32
        || (pixel_width as u64).saturating_mul(pixel_height as u64) > MAX_PIXELS
    {
        return None;
    }

    let png = ratex_render::render_to_png(
        &list,
        &ratex_render::RenderOptions {
            font_size: size,
            padding: PADDING,
            background_color: Color::new(0.0, 0.0, 0.0, 0.0),
            font_dir: FONT_DIR.to_owned(),
            device_pixel_ratio: DPR,
        },
    )
    .ok()?;
    let mut pixels: RgbaImage = image::load_from_memory(&png).ok()?.into_rgba8();
    let (width, height) = pixels.dimensions();
    if width > MAX_EDGE
        || height > MAX_EDGE
        || u64::from(width).saturating_mul(u64::from(height)) > MAX_PIXELS
    {
        return None;
    }
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let logical_width = width as f32 / DPR;
    let logical_height = height as f32 / DPR;
    Some((
        Arc::new(RenderImage::new([Frame::new(pixels)])),
        logical_width,
        logical_height,
    ))
}

fn has_only_embedded_glyphs(items: &[DisplayItem]) -> bool {
    let mut fonts = HashMap::<FontId, ab_glyph::FontArc>::new();
    items.iter().all(|item| {
        let DisplayItem::GlyphPath {
            font, char_code, ..
        } = item
        else {
            return true;
        };
        let Some(font_id) = FontId::parse(font) else {
            return false;
        };
        if matches!(
            font_id,
            FontId::CjkRegular | FontId::CjkFallback | FontId::EmojiFallback
        ) {
            return false;
        }
        let font = fonts.entry(font_id).or_insert_with(|| {
            let bytes = ratex_katex_fonts::ttf_bytes(font_filename(font_id))
                .expect("embedded KaTeX font is part of the ratex-katex-fonts crate");
            ab_glyph::FontArc::try_from_vec(bytes.into_owned())
                .expect("embedded KaTeX font bytes are valid TrueType data")
        });
        let character = ratex_font::katex_ttf_glyph_char(font_id, *char_code);
        let glyph = font.glyph_id(character);
        glyph.0 != 0 && (character.is_whitespace() || font.outline(glyph).is_some())
    })
}

fn is_whitespace_glyph(font: &str, char_code: u32) -> bool {
    FontId::parse(font)
        .is_some_and(|font_id| ratex_font::katex_ttf_glyph_char(font_id, char_code).is_whitespace())
}

fn font_filename(font: FontId) -> &'static str {
    match font {
        FontId::AmsRegular => "KaTeX_AMS-Regular.ttf",
        FontId::CaligraphicRegular => "KaTeX_Caligraphic-Regular.ttf",
        FontId::FrakturRegular => "KaTeX_Fraktur-Regular.ttf",
        FontId::FrakturBold => "KaTeX_Fraktur-Bold.ttf",
        FontId::MainBold => "KaTeX_Main-Bold.ttf",
        FontId::MainBoldItalic => "KaTeX_Main-BoldItalic.ttf",
        FontId::MainItalic => "KaTeX_Main-Italic.ttf",
        FontId::MainRegular => "KaTeX_Main-Regular.ttf",
        FontId::MathBoldItalic => "KaTeX_Math-BoldItalic.ttf",
        FontId::MathItalic => "KaTeX_Math-Italic.ttf",
        FontId::SansSerifBold => "KaTeX_SansSerif-Bold.ttf",
        FontId::SansSerifItalic => "KaTeX_SansSerif-Italic.ttf",
        FontId::SansSerifRegular => "KaTeX_SansSerif-Regular.ttf",
        FontId::ScriptRegular => "KaTeX_Script-Regular.ttf",
        FontId::Size1Regular => "KaTeX_Size1-Regular.ttf",
        FontId::Size2Regular => "KaTeX_Size2-Regular.ttf",
        FontId::Size3Regular => "KaTeX_Size3-Regular.ttf",
        FontId::Size4Regular => "KaTeX_Size4-Regular.ttf",
        FontId::TypewriterRegular => "KaTeX_Typewriter-Regular.ttf",
        FontId::CjkRegular | FontId::CjkFallback | FontId::EmojiFallback => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_inline_and_display_math_with_fraction_radical_sum_and_matrix() {
        for (source, display) in [
            (r"\frac{a}{b}", false),
            (r"\sqrt{x^2+1}", false),
            (r"\sum_{i=1}^{n} i", true),
            (r"\begin{matrix}a&b\\c&d\end{matrix}", true),
        ] {
            let (image, width, height) =
                render(source, display, 16.0, 0x3578a6).expect("supported formula should render");
            assert_eq!(image.frame_count(), 1);
            assert!(width > 0.0 && height > 0.0);
            let pixels = image.as_bytes(0).unwrap();
            assert!(pixels.chunks_exact(4).any(|pixel| pixel[3] > 0));
            assert!(pixels.chunks_exact(4).any(|pixel| pixel[3] == 0));
        }
    }

    #[test]
    fn rejects_invalid_oversized_or_external_font_input() {
        assert!(render(r"\notACommand", false, 16.0, 0).is_none());
        assert!(render(&"x".repeat(MAX_SOURCE_BYTES + 1), false, 16.0, 0).is_none());
        assert!(render("", false, 16.0, 0).is_none());
        assert!(render("x", false, f32::NAN, 0).is_none());
        assert!(render(r"\text{中}", false, 16.0, 0).is_none());
        assert!(render(r"\rule{1000em}{1000em}", true, 16.0, 0).is_none());
    }

    #[test]
    fn image_bytes_are_bgra_and_formula_key_is_complete() {
        let (image, _, _) = render("x", false, 18.0, 0xff0000).unwrap();
        let pixels = image.as_bytes(0).unwrap();
        assert!(
            pixels
                .chunks_exact(4)
                .any(|pixel| pixel[2] > 0 && pixel[0] == 0 && pixel[3] > 0)
        );

        let key = FormulaKey {
            source: "x".into(),
            display: false,
            size: 18,
            color: 0xff0000,
        };
        let different = FormulaKey {
            color: 0x00ff00,
            ..key.clone()
        };
        assert_ne!(key, different);
    }
}
