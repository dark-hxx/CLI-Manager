//! Hand-drawn 64 × 56 pixel layers. Pixels are premultiplied ARGB (BGRA in a Windows DIB).
pub const W: i32 = 64;
pub const H: i32 = 56;
pub type Pixels = [u32; (W * H) as usize];

const INK: u32 = 0xff422638;
const FUR: u32 = 0xffffad54;
const LIGHT: u32 = 0xffffcf77;
const RUST: u32 = 0xffe16a3e;
const MILK: u32 = 0xfffff2d9;
const SHADE: u32 = 0xfff5c9a2;
const PINK: u32 = 0xffff8788;
const MINT: u32 = 0xff45d5bb;
const WHITE: u32 = 0xffffffff;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub enum Mood {
    #[default]
    Idle,
    Happy,
    Eating,
    Asleep,
    Carried,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Frame {
    pub mood: Mood,
    pub tick: u32,
}

struct Canvas(Pixels);

impl Canvas {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        for row in y.max(0)..(y + h).min(H) {
            for col in x.max(0)..(x + w).min(W) {
                self.0[(row * W + col) as usize] = color;
            }
        }
    }

    fn oval(&mut self, x: i32, y: i32, rx: i32, ry: i32, color: u32) {
        for dy in -ry..=ry {
            let half = (rx as f32 * (1. - (dy as f32 / ry as f32).powi(2)).sqrt()).round() as i32;
            self.rect(x - half, y + dy, half * 2 + 1, 1, color);
        }
    }

    fn tuft(&mut self, x: i32, y: i32, color: u32) {
        self.rect(x - 2, y, 5, 1, color);
        self.rect(x, y - 2, 1, 5, color);
    }

    fn body(&mut self, swish: i32, up: i32) {
        // Curl the tail up behind the right hip.
        for (radius, color) in [(5, INK), (3, FUR)] {
            for (i, (x, y)) in [
                (39, 48),
                (44, 48),
                (49, 47),
                (52, 44),
                (53, 40),
                (53, 36),
                (52, 33),
            ]
            .into_iter()
            .enumerate()
            {
                let shade = match (radius, i) {
                    (3, 3 | 5) => RUST,
                    (3, 6) => MILK,
                    _ => color,
                };
                self.oval(x + swish * i as i32 / 6, y, radius, radius, shade);
            }
        }
        self.oval(30, 42 - up, 15, 11, INK);
        self.oval(30, 42 - up, 13, 9, RUST);
        self.oval(30, 41 - up, 12, 9, FUR);
        self.oval(30, 45 - up, 8, 6, MILK);
        for side in [-1, 1] {
            let x = 30 + side * 9;
            self.rect(x - 5, 47 - up, 11, 5, INK);
            self.rect(x - 4, 51 - up, 9, 3, INK);
            self.rect(x - 3, 47 - up, 7, 5, MILK);
            self.rect(x - 4, 49 - up, 9, 2, MILK);
            self.rect(x - 1, 50 - up, 1, 2, SHADE);
            self.rect(x + 2, 50 - up, 1, 2, SHADE);
        }
        self.rect(20, 37 - up, 21, 6, INK);
        self.rect(21, 38 - up, 19, 4, 0xff148889);
        self.rect(22, 39 - up, 17, 2, MINT);
        self.oval(30, 43 - up, 4, 4, INK);
        self.oval(30, 43 - up, 3, 3, 0xffffbc28);
        self.rect(28, 41 - up, 3, 2, 0xfffff38a);
        self.rect(30, 44 - up, 1, 3, INK);
    }

    fn head(&mut self, y: i32, frame: Frame) {
        let t = frame.tick;
        let sleep = frame.mood == Mood::Asleep;
        let happy = frame.mood == Mood::Happy;
        // Two stepped triangles with little tufts of ear fur.
        for s in [-1, 1] {
            for dy in 0..16 {
                let outer = 13 + (dy / 2).min(4);
                let inner = 11 - dy * 3 / 4;
                for dx in inner..=outer {
                    let color = if dy < 2 || dx > outer - 2 || dx < inner + 2 {
                        INK
                    } else if dy > 5 && dx <= outer - 4 && dx >= inner + 4 {
                        PINK
                    } else {
                        LIGHT
                    };
                    self.rect(30 + dx * s, y + dy, 1, 1, color);
                }
            }
        }
        for (dy, half) in [
            6, 10, 13, 14, 15, 16, 16, 17, 17, 18, 18, 18, 18, 18, 18, 18, 18, 18, 17, 17, 16, 15,
            13, 10, 6,
        ]
        .into_iter()
        .enumerate()
        {
            self.rect(30 - half, y + 8 + dy as i32, half * 2 + 1, 1, INK);
            if (2..23).contains(&dy) {
                let color = match dy {
                    2..=3 => LIGHT,
                    4..=15 => FUR,
                    16..=20 => MILK,
                    _ => SHADE,
                };
                self.rect(32 - half, y + 8 + dy as i32, half * 2 - 3, 1, color);
            }
        }
        self.rect(29, y + 10, 3, 5, RUST);
        self.rect(30, y + 15, 1, 1, RUST);
        for s in [-1, 1] {
            self.rect(29 + s * 5, y + 11, 3, 3, RUST);
            self.rect(30 + s * 5, y + 14, 1, 1, RUST);
            self.rect(28 + s * 14, y + 18, 5, 2, RUST);
            self.rect(29 + s * 15, y + 21, 3, 1, RUST);
            self.oval(30 + s * 6, y + 24, 6, 4, MILK);
            self.rect(28 + s * 12, y + 23, 5, 2, PINK);
            for (dx, dy) in [(16, 24), (19, 23), (16, 26), (19, 27)] {
                self.rect(29 + s * dx, y + dy, 3, 1, INK);
            }
            let eye = 30 + s * 8;
            if sleep || happy || (frame.mood == Mood::Idle && t % 38 == 32) {
                let bend = if happy { -1 } else { 1 };
                self.rect(eye - 2, y + 20 + bend, 5, 1, INK);
                for edge in [-1, 1] {
                    self.rect(eye + edge * 2, y + 20, 1, 1, INK);
                    self.rect(eye + edge * 3, y + 20 - bend, 1, 1, INK);
                }
            } else {
                self.rect(eye - 2, y + 17, 5, 6, INK);
                self.rect(eye - 1, y + 16, 3, 8, INK);
                self.rect(eye - 1, y + 17, 2, 2, WHITE);
                self.rect(eye + 1, y + 21, 1, 1, 0xffc28d68);
            }
        }
        self.oval(30, y + 23, 4, 3, MILK);
        self.rect(28, y + 22, 5, 1, INK);
        self.rect(29, y + 23, 3, 1, INK);
        self.rect(30, y + 24, 1, 2, INK);
        for s in [-1, 1] {
            self.rect(29 + s * 2, y + 26, 3, 1, INK);
            self.rect(30 + s * 4, y + 25, 1, 1, INK);
        }
        if happy || frame.mood == Mood::Carried {
            self.rect(28, y + 26, 5, 3, INK);
            self.rect(29, y + 27, 3, 2, PINK);
        }
    }

    fn fish(&mut self, y: i32) {
        self.rect(34, y - 4, 6, 9, INK);
        self.rect(35, y - 2, 3, 5, MINT);
        self.oval(28, y, 8, 5, INK);
        self.oval(28, y, 6, 3, 0xff61c6e3);
        self.rect(24, y - 2, 7, 1, WHITE);
        self.rect(24, y, 2, 2, INK);
        self.rect(30, y, 1, 2, 0xff2282ae);
        for x in [20, 40] {
            self.oval(x, y + 3, 4, 4, INK);
            self.oval(x, y + 3, 3, 3, MILK);
        }
    }

    fn heart(&mut self, x: i32, y: i32) {
        for (row, half) in [3, 4, 4, 4, 3, 2, 1, 0].into_iter().enumerate() {
            self.rect(x - half, y + row as i32, 2 * half + 1, 1, 0xffed426d);
        }
        self.rect(x, y, 1, 1, 0);
        self.rect(x - 3, y + 1, 2, 2, 0xffffbad2);
    }

    fn finish(self) -> Pixels {
        let mut pixels = self.0;
        // Pale rim keeps the silhouette readable against dark desktops.
        for (i, c) in self.0.iter().enumerate() {
            if *c == 0
                && [
                    i.wrapping_sub(1),
                    i + 1,
                    i.wrapping_sub(W as usize),
                    i + W as usize,
                ]
                .iter()
                .any(|j| self.0.get(*j).is_some_and(|p| *p >> 24 == 255))
            {
                pixels[i] = MILK;
            }
        }
        pixels
    }
}

impl Frame {
    pub fn draw(self) -> Pixels {
        let mut c = Canvas([0; (W * H) as usize]);
        let t = self.tick as i32;
        let breath = (t % 16 < 7) as i32;
        let (y, swish) = match self.mood {
            Mood::Happy => (6 - [0, 2, 3, 2, 0][t as usize % 5], 2),
            Mood::Carried => (4, 0),
            Mood::Eating => (6 + t / 2 % 2, -1),
            Mood::Asleep => (11 + breath, -3),
            Mood::Idle => (6 + breath, [-2, -1, 0, 1, 2, 1, 0, -1][t as usize / 2 % 8]),
        };
        if self.mood != Mood::Carried {
            c.oval(32, 52, 22, 3, 0x380f0910);
        }
        c.body(swish, if self.mood == Mood::Carried { 3 } else { 0 });
        c.head(y, self);
        match self.mood {
            Mood::Happy => {
                c.heart(49 + t % 3, 11 - t / 2);
                c.tuft(10, 16 - t % 6, 0xffffbd39);
                c.tuft(55, 21 - t % 4, WHITE);
            }
            Mood::Eating => c.fish(36 + t / 2 % 2),
            Mood::Asleep => {
                for i in 0..2 {
                    let (x, y) = (48 + i * 7, 11 - i * 6 - t / 4 % 4);
                    c.rect(x, y, 5, 1, INK);
                    c.rect(x, y + 4, 5, 1, INK);
                    for j in 1..4 {
                        c.rect(x + 4 - j, y + j, 1, 1, INK);
                    }
                }
            }
            _ => {}
        }
        c.finish()
    }
}
