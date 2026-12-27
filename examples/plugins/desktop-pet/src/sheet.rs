//! Codex sprite sheets are static WebP images, not animated WebP files.
use crate::sprite::Mood;
use anyhow::{Result, ensure};
use image_webp::WebPDecoder;
use std::io::Cursor;

const WIDTH: usize = 192;
const HEIGHT: usize = 208;
const STRIDE: usize = WIDTH * 8;
const FRAMES: [usize; 9] = [6, 8, 8, 8, 8, 8, 6, 6, 6];

pub use clim_plugin_sdk::Activity;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell(usize, usize);

#[derive(Clone, Copy)]
struct Bounds {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

pub struct Sheet {
    pixels: Vec<u8>,
    bounds: [Option<Bounds>; 9],
}

impl Sheet {
    pub fn decode(bytes: &[u8], version: u32) -> Result<Self> {
        let mut decoder = WebPDecoder::new(Cursor::new(bytes))?;
        decoder.set_memory_limit(32 * 1024 * 1024);
        let rows = match version {
            1 => 9,
            2 => 11,
            _ => anyhow::bail!("不支持此精灵图版本 / Unsupported sprite version"),
        };
        ensure!(
            !decoder.is_animated() && decoder.dimensions() == (STRIDE as u32, HEIGHT as u32 * rows),
            "图集尺寸错误：V1 1536×1872，V2 1536×2288 / Invalid sprite dimensions"
        );
        let channels = if decoder.has_alpha() { 4 } else { 3 };
        let mut pixels = vec![0; STRIDE * HEIGHT * rows as usize * channels];
        decoder.read_image(&mut pixels)?;
        // Only the first nine rows participate in the original status map.
        pixels.truncate(STRIDE * HEIGHT * 9 * channels);
        if channels == 3 {
            pixels = pixels
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect();
        } else {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                let a = pixel[3] as u16;
                for c in &mut pixel[..3] {
                    *c = ((*c as u16 * a + 127) / 255) as u8;
                }
            }
        }
        let mut sheet = Self {
            pixels,
            bounds: [None; 9],
        };
        for row in [0, 5, 6, 7, 8] {
            sheet.bounds[row] = sheet.measure(row);
        }
        ensure!(
            sheet.bounds[0].is_some(),
            "空闲动画为空 / Empty idle animation"
        );
        Ok(sheet)
    }

    // Use the union of all non-transparent frames so breathing doesn't move the anchor.
    fn measure(&self, row: usize) -> Option<Bounds> {
        let (mut left, mut top, mut right, mut bottom) = (WIDTH, HEIGHT, 0, 0);
        for y in 0..HEIGHT {
            let start = (row * HEIGHT + y) * STRIDE * 4;
            for x in 0..FRAMES[row] * WIDTH {
                if self.pixels[start + x * 4 + 3] > 4 {
                    left = left.min(x % WIDTH);
                    top = top.min(y);
                    right = right.max(x % WIDTH + 1);
                    bottom = bottom.max(y + 1);
                }
            }
        }
        if right == 0 {
            return None;
        }
        Some(Bounds {
            x: left,
            y: top,
            w: right - left,
            h: bottom - top,
        })
    }

    pub fn cell(&self, mood: Mood, activity: Activity, elapsed_ms: u128) -> Cell {
        let mut row = match mood {
            Mood::Happy | Mood::Eating => 8,
            Mood::Carried => 6,
            Mood::Asleep => 0,
            Mood::Idle => match activity {
                Activity::Idle => 0,
                Activity::Working => 7,
                Activity::Waiting => 6,
                Activity::Success => 8,
                Activity::Error => 5,
            },
        };
        if self.bounds[row].is_none() {
            row = 0;
        }
        Cell(row, (elapsed_ms / 260 % FRAMES[row] as u128) as usize)
    }

    pub fn render(&self, Cell(row, frame): Cell, w: usize, h: usize) -> Vec<u32> {
        let mut out = vec![0; w * h];
        let Some(b) = self.bounds[row] else {
            return out;
        };
        let scale = (w as f32 / b.w as f32).min(h as f32 / b.h as f32) * 0.92;
        let dw = (b.w as f32 * scale).round().max(1.) as usize;
        let dh = (b.h as f32 * scale).round().max(1.) as usize;
        let axis = |i: usize, n: usize, source: usize| {
            let v =
                ((i as f32 + 0.5) * source as f32 / n as f32 - 0.5).clamp(0., (source - 1) as f32);
            (v as usize, ((v as usize) + 1).min(source - 1), v.fract())
        };
        let offset = (row * HEIGHT + b.y) * STRIDE + frame * WIDTH + b.x;
        for y in 0..dh {
            let (y0, y1, fy) = axis(y, dh, b.h);
            for x in 0..dw {
                let (x0, x1, fx) = axis(x, dw, b.w);
                let channel = |c: usize| {
                    let at =
                        |x: usize, y: usize| self.pixels[(offset + y * STRIDE + x) * 4 + c] as f32;
                    let sample = |y| at(x0, y) * (1. - fx) + at(x1, y) * fx;
                    (sample(y0) * (1. - fy) + sample(y1) * fy).round() as u32
                };
                out[(y + (h - dh) / 2) * w + x + (w - dw) / 2] =
                    channel(3) << 24 | channel(0) << 16 | channel(1) << 8 | channel(2);
            }
        }
        out
    }
}
