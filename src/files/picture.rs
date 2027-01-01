//! Project images are decoded off the UI thread. GPUI never receives a path or URL.
use super::*;
use gpui::{ObjectFit, RenderImage, canvas, img};
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
};
use resvg::{tiny_skia, usvg};
use std::{io::Cursor, sync::Arc};

const FILE_LIMIT: u64 = 5 * 1024 * 1024;
const PIXEL_LIMIT: u64 = 12_000_000;
const PREVIEW_EDGE: u32 = 2048;

pub(super) struct Picture {
    data: Arc<RenderImage>,
    bytes: usize,
}

pub(super) fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg"
            )
        })
}

pub(super) fn load(root: &Path, path: &Path) -> Result<Picture, Issue> {
    if !is_image(path) {
        return Err(Issue::Unsupported);
    }
    let bytes = if let Some(place) = Place::parse(root) {
        remote::read(&place, path, FILE_LIMIT as usize)
            .map_err(|e| match e {
                Issue::Large => Issue::ImageLarge,
                other => other,
            })?
            .1
    } else {
        #[cfg(windows)]
        let _guard = operations::pin_parents(
            &operations::checked_root(root)?,
            path.parent().ok_or(Issue::Outside)?,
        )?;
        let file = text_buffer::open_read(&resolve(root, path)?, true)?;
        let meta = file.metadata()?;
        if !meta.is_file() || is_link(&meta) || text_buffer::identity(&file)?.1 {
            return Err(Issue::Outside);
        }
        if meta.len() > FILE_LIMIT {
            return Err(Issue::ImageLarge);
        }
        let mut data = Vec::with_capacity(meta.len() as usize);
        file.take(FILE_LIMIT + 1).read_to_end(&mut data)?;
        if data.len() as u64 > FILE_LIMIT {
            return Err(Issue::ImageLarge);
        }
        data
    };
    let mut frames = match ImageFormat::from_path(path) {
        Ok(format) => raster(&bytes, format)?,
        Err(_) => vec![svg(&bytes)?],
    };
    // GPUI's RenderImage uses unpremultiplied BGRA.
    for frame in &mut frames {
        for pixel in frame.buffer_mut().pixels_mut() {
            pixel.0.swap(0, 2);
        }
    }
    Ok(Picture {
        data: Arc::new(RenderImage::new(frames)),
        bytes: bytes.len(),
    })
}

fn pixels((w, h): (u32, u32)) -> Result<u64, Issue> {
    let count = u64::from(w) * u64::from(h);
    match count {
        0 => Err(Issue::Unsupported),
        1..=PIXEL_LIMIT => Ok(count),
        _ => Err(Issue::ImageLarge),
    }
}

fn still(image: DynamicImage) -> Frame {
    let image = if image.width().max(image.height()) > PREVIEW_EDGE {
        image.thumbnail(PREVIEW_EDGE, PREVIEW_EDGE)
    } else {
        image
    };
    Frame::new(image.into_rgba8())
}

fn animation(frames: image::Frames<'_>, count: u64) -> Result<Vec<Frame>, Issue> {
    // Large animations fall back to a poster, not a misleading partial loop.
    let limit = (4_000_000 / count).min(120) as usize;
    let mut out = Vec::new();
    for result in frames {
        let frame = result.map_err(|_| Issue::Unsupported)?;
        let (w, h) = frame.buffer().dimensions();
        if limit <= 1 || w.max(h) > PREVIEW_EDGE {
            return Ok(vec![still(DynamicImage::ImageRgba8(frame.into_buffer()))]);
        }
        if out.len() == limit {
            out.truncate(1);
            break;
        }
        out.push(frame);
    }
    if out.is_empty() {
        return Err(Issue::Unsupported);
    }
    Ok(out)
}

fn raster(bytes: &[u8], format: ImageFormat) -> Result<Vec<Frame>, Issue> {
    let input = Cursor::new(bytes);
    let mut limits = Limits::default();
    limits.max_alloc = Some(PIXEL_LIMIT * 8);
    let unsupported = |_| Issue::Unsupported;
    let mut decoder: Box<dyn ImageDecoder + '_> = match format {
        ImageFormat::Gif => {
            let mut gif = GifDecoder::new(input).map_err(unsupported)?;
            let count = pixels(gif.dimensions())?;
            gif.set_limits(limits).map_err(unsupported)?;
            return animation(gif.into_frames(), count);
        }
        ImageFormat::Png => {
            let png = PngDecoder::with_limits(input, limits).map_err(unsupported)?;
            if png.is_apng().map_err(unsupported)? {
                let count = pixels(png.dimensions())?;
                return animation(png.apng().map_err(unsupported)?.into_frames(), count);
            }
            Box::new(png)
        }
        ImageFormat::WebP => {
            let webp = WebPDecoder::new(input).map_err(unsupported)?;
            if webp.has_animation() {
                let count = pixels(webp.dimensions())?;
                return animation(webp.into_frames(), count);
            }
            Box::new(webp)
        }
        _ => {
            let mut reader = ImageReader::with_format(input, format);
            reader.limits(limits);
            Box::new(reader.into_decoder().map_err(unsupported)?)
        }
    };
    pixels(decoder.dimensions())?;
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).map_err(unsupported)?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Ok(vec![still(image)])
}

fn svg(bytes: &[u8]) -> Result<Frame, Issue> {
    use usvg::roxmltree::{Document, ParsingOptions};
    // No SVGZ, DTD, nested resources, recursive references, filters or scripting.
    let xml = std::str::from_utf8(bytes).map_err(|_| Issue::Unsupported)?;
    let doc = Document::parse_with_options(
        xml,
        ParsingOptions {
            nodes_limit: 10_000,
            allow_dtd: false,
            ..Default::default()
        },
    )
    .map_err(|_| Issue::Unsupported)?;
    for node in doc.descendants().filter(|n| n.is_element()) {
        if node.ancestors().take(33).count() > 32
            || !matches!(
                node.tag_name().name(),
                "svg"
                    | "g"
                    | "defs"
                    | "title"
                    | "desc"
                    | "path"
                    | "circle"
                    | "ellipse"
                    | "polygon"
                    | "polyline"
                    | "rect"
                    | "line"
                    | "linearGradient"
                    | "radialGradient"
                    | "stop"
            )
            || node.attributes().any(|a| a.name() == "href")
        {
            return Err(Issue::Unsupported);
        }
    }
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_xmltree(&doc, &options).map_err(|_| Issue::Unsupported)?;
    let size = tree.size().to_int_size();
    pixels((size.width(), size.height()))?;
    let scale = (PREVIEW_EDGE as f32 / size.width().max(size.height()) as f32).min(1.);
    // Opacity and transforms can create huge off-screen layers even for tiny SVGs.
    let mut budget = PIXEL_LIMIT as f32;
    let mut groups = vec![tree.root()];
    while let Some(group) = groups.pop() {
        for node in group.children() {
            if let usvg::Node::Group(child) = node {
                if child.should_isolate() {
                    let bounds = child.abs_layer_bounding_box();
                    budget -= ((bounds.width() * scale).ceil() + 4.)
                        * ((bounds.height() * scale).ceil() + 4.);
                    if !budget.is_finite() || budget < 0. {
                        return Err(Issue::ImageLarge);
                    }
                }
                groups.push(child);
            }
        }
    }
    let (w, h) = (
        (size.width() as f32 * scale).ceil() as u32,
        (size.height() as f32 * scale).ceil() as u32,
    );
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or(Issue::Unsupported)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    image::RgbaImage::from_raw(w, h, pixmap.take_demultiplied())
        .map(Frame::new)
        .ok_or(Issue::Unsupported)
}

impl Picture {
    pub(super) fn resident_bytes(&self) -> usize {
        (0..self.data.frame_count())
            .filter_map(|frame| self.data.as_bytes(frame))
            .map(<[u8]>::len)
            .sum()
    }

    pub(super) fn panel(&self, p: Theme) -> Div {
        let data = self.data.clone();
        let id = data.id.0;
        // RenderImage bypasses GPUI's asset cache. Remove its atlas entries as
        // soon as this preview is no longer on screen, even if the tab is kept.
        let lifetime = canvas(
            move |_, window, cx| {
                window.use_keyed_state(("preview-atlas", id), cx, |_, cx| {
                    cx.on_release(move |_, app| app.drop_image(data, None))
                        .detach();
                });
            },
            |_, _, _, _| {},
        );
        col()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .p(px(16.))
            .gap(px(12.))
            .bg(rgb(p.bg))
            .child(lifetime.absolute())
            .child(
                img(self.data.clone())
                    .id(("picture", id))
                    .max_w_full()
                    .max_h_full()
                    .min_h_0()
                    .object_fit(ObjectFit::Contain)
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(p.line)),
            )
            .child(
                row()
                    .flex_none()
                    .gap(px(8.))
                    .child(crate::artwork::image("file/image", 13.))
                    .child(text(
                        format!("{:.1} KB", self.bytes as f64 / 1024.),
                        12.,
                        p.muted,
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_preview_reads_relative_files_and_swaps_red_and_blue() {
        let root = tempfile::tempdir().unwrap();
        let relative = Path::new("折线 图.PNG");
        image::RgbaImage::from_pixel(1, 1, image::Rgba([12, 34, 56, 128]))
            .save(root.path().join(relative))
            .unwrap();
        let image = load(root.path(), relative).unwrap();
        assert_eq!(image.resident_bytes(), 4);
        assert_eq!(image.data.as_bytes(0).unwrap(), [56, 34, 12, 128]);
        assert_eq!(
            image.bytes as u64,
            root.path().join(relative).metadata().unwrap().len()
        );
        assert!(matches!(
            load(root.path(), Path::new("../x.png")),
            Err(Issue::Outside)
        ));
        let alias = Path::new("alias.png");
        fs::hard_link(root.path().join(relative), root.path().join(alias)).unwrap();
        assert!(matches!(load(root.path(), alias), Err(Issue::Outside)));
    }

    #[test]
    fn byte_and_pixel_limits_are_checked_before_rendering() {
        let root = tempfile::tempdir().unwrap();
        let file = Path::new("large.gif");
        fs::File::create(root.path().join(file))
            .unwrap()
            .set_len(FILE_LIMIT + 1)
            .unwrap();
        assert!(matches!(load(root.path(), file), Err(Issue::ImageLarge)));
        assert_eq!(pixels((4000, 3000)), Ok(PIXEL_LIMIT));
        assert_eq!(pixels((4000, 3001)), Err(Issue::ImageLarge));
        assert!(matches!(
            raster(b"not a PNG", ImageFormat::Png),
            Err(Issue::Unsupported)
        ));
        assert!(!is_image(Path::new("readme.md")));
    }

    #[test]
    fn animated_gif_preserves_frames_and_delay() {
        let mut bytes = Vec::new();
        let delay = image::Delay::from_numer_denom_ms(100, 1);
        let frame = Frame::from_parts(image::RgbaImage::new(4, 4), 0, 0, delay);
        image::codecs::gif::GifEncoder::new(&mut bytes)
            .encode_frames([frame.clone(), frame])
            .unwrap();
        let frames = raster(&bytes, ImageFormat::Gif).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1].delay(), delay);
    }

    #[test]
    fn svg_accepts_basic_shapes_but_not_nested_references_or_excessive_sizes() {
        let render = |content: &str| {
            let xml = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1">{content}</svg>"#
            );
            svg(xml.as_bytes())
        };
        let frame = render(r#"<rect width="2" height="1" fill="red"/>"#).unwrap();
        assert_eq!(frame.buffer().get_pixel(0, 0).0, [255, 0, 0, 255]);
        for child in [
            "<image href='file:///test.png'/>",
            "<image href='data:image/png;base64,AAAA'/>",
            "<use href='#recursive'/>",
            "<filter/>",
        ] {
            assert!(matches!(render(child), Err(Issue::Unsupported)));
        }
        let xml = br#"<svg xmlns="http://www.w3.org/2000/svg" width="4000" height="3001"/>"#;
        assert!(matches!(svg(xml), Err(Issue::ImageLarge)));
        assert!(matches!(
            render(r#"<g opacity="0.5"><rect width="6000" height="6000"/></g>"#),
            Err(Issue::ImageLarge)
        ));
    }
}
