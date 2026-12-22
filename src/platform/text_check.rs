use super::{CODE_FONT, UI_FONTS};
use anyhow::{Context, Result, ensure};
use gpui::{FontRun, PlatformTextSystem, RenderGlyphParams, font, px};

// NoopTextSystem also returns plausible line widths. Check the painted pixels,
// using the actual fallback face chosen for each character by the shaper.
pub(crate) fn verify(system: &dyn PlatformTextSystem) -> Result<()> {
    for family in [UI_FONTS[0], CODE_FONT] {
        let font_id = system
            .font_id(&font(family))
            .with_context(|| format!("font: {family}"))?;
        for sample in ["终", "A", "7"] {
            let run = FontRun {
                font_id,
                len: sample.len(),
            };
            let line = system.layout_line(sample, px(14.), &[run]);
            let (face, glyph) = line
                .runs
                .iter()
                .find_map(|r| r.glyphs.first().map(|g| (r.font_id, g)))
                .with_context(|| format!("No glyph for {family}: {sample}"))?;
            ensure!(glyph.id.0 != 0, "Missing glyph for {family}: {sample}");
            let params = RenderGlyphParams {
                font_id: face,
                glyph_id: glyph.id,
                font_size: line.font_size,
                subpixel_variant: Default::default(),
                scale_factor: 2.,
                is_emoji: glyph.is_emoji,
                subpixel_rendering: false,
                dilation: 0,
            };
            let bounds = system.glyph_raster_bounds(&params)?;
            let (_, pixels) = system.rasterize_glyph(&params, bounds)?;
            ensure!(
                pixels.iter().any(|&pixel| pixel != 0),
                "Blank glyph for {family}: {sample}; check gpui_platform/font-kit"
            );
        }
    }
    Ok(())
}

#[test]
fn rejects_layout_without_visible_pixels() {
    let err = verify(&gpui::NoopTextSystem::new()).unwrap_err();
    assert!(err.to_string().contains("Blank glyph"));
}
