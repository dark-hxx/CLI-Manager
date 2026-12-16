//! Workspace colors are independent of the PTY's ANSI table.
use crate::{model::Language, style::*};
use gpui::{Div, FontWeight, div, prelude::*, px, relative, rgb};

pub(super) struct Palette {
    name: [&'static str; 2],
    description: [&'static str; 2],
    surface: u32,
    ink: u32,
    accent: u32,
}
const fn palette(
    zh: &'static str,
    en: &'static str,
    detail: &'static str,
    english: &'static str,
    colors: [u32; 3],
) -> Palette {
    Palette {
        name: [zh, en],
        description: [detail, english],
        surface: colors[0],
        ink: colors[1],
        accent: colors[2],
    }
}
pub(super) const DARK: [Palette; 12] = [
    palette(
        "Code 深空",
        "Code Midnight",
        "中性炭灰，清晰的代码蓝",
        "Charcoal with clear blue accents",
        [0x1f1f1f, 0xe3e3e3, 0x75bfff],
    ),
    palette(
        "Nord 极夜",
        "Nord Frost",
        "蓝灰层次与冰青色高光",
        "Frosted blue and polar cyan",
        [0x2e3440, 0xeceff4, 0x88c0d0],
    ),
    palette(
        "Rosé 松月",
        "Rosé Moon",
        "柔和的紫灰与浅玫瑰色",
        "Muted violet and soft rose",
        [0x232136, 0xe0def4, 0xebbcba],
    ),
    palette(
        "夜靛蓝",
        "Night Indigo",
        "深夜靛蓝，冷色点缀",
        "Midnight blue with cool highlights",
        [0x1a1b26, 0xc0caf5, 0x7aa2f7],
    ),
    palette(
        "森林夜",
        "Forest Night",
        "深林绿底，柔和低亮度",
        "Quiet, low-light greens",
        [0x111714, 0xd8e5dc, 0x52a36e],
    ),
    palette(
        "石墨红",
        "Graphite Red",
        "中性黑灰，朱红强调",
        "Warm graphite with vermilion",
        [0x171616, 0xe6dfdb, 0xc95b4a],
    ),
    palette(
        "Investment Platform",
        "Investment Platform",
        "深海军蓝与琥珀金",
        "Navy surfaces with amber accents",
        [0x0f172a, 0xf8fafc, 0xf59e0b],
    ),
    palette(
        "GitHub Dark",
        "GitHub Dark",
        "中性深灰，明亮蓝色强调",
        "Neutral slate with bright blue",
        [0x24292f, 0xf0f3f6, 0x58a6ff],
    ),
    palette(
        "Catppuccin Mocha",
        "Catppuccin Mocha",
        "柔和紫黑，淡蓝高光",
        "Mocha with pastel blue",
        [0x1e1e2e, 0xcdd6f4, 0x89b4fa],
    ),
    palette(
        "终端监控绿",
        "Terminal Green",
        "近黑底色，荧光绿强调",
        "Near black with electric green",
        [0x0a0a0a, 0xe2e2e2, 0x3dd68c],
    ),
    palette(
        "Dracula Purple",
        "Dracula Purple",
        "深紫灰与明亮薰衣草色",
        "Dark violet with lavender",
        [0x282a36, 0xf8f8f2, 0xbd93f9],
    ),
    palette(
        "Carbon Black",
        "Carbon Black",
        "碳黑底色，高对比蓝紫",
        "Carbon with cool blue accents",
        [0x161616, 0xf2f4f8, 0x78a9ff],
    ),
];
pub(super) const LIGHT: [Palette; 12] = [
    palette(
        "Code 晴昼",
        "Code Daylight",
        "冷白底色，清爽代码蓝",
        "Soft white with editor blue",
        [0xf5f7fa, 0x24292f, 0x0969da],
    ),
    palette(
        "Nord 雪原",
        "Nord Snow",
        "冷调雪白与蓝灰",
        "Snow and blue slate",
        [0xeceff4, 0x2e3440, 0x356779],
    ),
    palette(
        "Rosé 晨曦",
        "Rosé Dawn",
        "暖底色与干玫瑰色",
        "Warm dawn with dusty rose",
        [0xfaf4ed, 0x464261, 0x96506b],
    ),
    palette(
        "暖米纸",
        "Warm Paper",
        "浅米纸面，赭石强调",
        "Parchment and ochre",
        [0xf8f4ec, 0x2d261d, 0xc46a2d],
    ),
    palette(
        "奶油绿",
        "Cream Green",
        "柔和米白与草木绿",
        "Cream and leaf green",
        [0xf6f7f1, 0x1f2a20, 0x3f7a4f],
    ),
    palette(
        "黑白朱砂",
        "Ink Red",
        "素色纸面，朱砂点缀",
        "Black ink and cinnabar",
        [0xf7f7f5, 0x1f1f1c, 0xc43d2f],
    ),
    palette(
        "翡翠雾",
        "Emerald Mist",
        "清透白底与翡翠绿",
        "Mist with fresh emerald",
        [0xfbfdfc, 0x18211d, 0x039d74],
    ),
    palette(
        "SaaS Dashboard",
        "SaaS Dashboard",
        "冷白背景与高亮蓝",
        "Ice white and bright blue",
        [0xf8fbff, 0x1e293b, 0x3b82f6],
    ),
    palette(
        "Apple Pure",
        "Apple Pure",
        "纯白与明亮的蓝色",
        "Pure white and blue",
        [0xffffff, 0x1d1d1f, 0x007aff],
    ),
    palette(
        "Apple Mist",
        "Apple Mist",
        "雾灰衬底，浅蓝强调",
        "Pearl gray with cool blue",
        [0xfcfcfd, 0x1c1f23, 0x0a84ff],
    ),
    palette(
        "Apple Warm",
        "Apple Warm",
        "暖白衬底，橙色强调",
        "Warm white and orange",
        [0xfdfcf9, 0x1f1d1a, 0xff9f0a],
    ),
    palette(
        "Apple Mono",
        "Apple Mono",
        "黑白灰阶，极简对比",
        "Minimal grayscale contrast",
        [0xffffff, 0x1d1d1f, 0x3a3a3c],
    ),
];

pub(crate) fn mix(base: u32, tint: u32, pct: u32) -> u32 {
    [0u32, 8, 16]
        .into_iter()
        .map(|n| {
            let a = (base >> n) & 255;
            let b = (tint >> n) & 255;
            ((a * (100 - pct) + b * pct + 50) / 100) << n
        })
        .sum()
}
pub(crate) fn ratio(a: u32, b: u32) -> f64 {
    fn luminance(rgb: u32) -> f64 {
        let component = |n: u32| {
            let v = f64::from((rgb >> n) & 255) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * component(16) + 0.7152 * component(8) + 0.0722 * component(0)
    }
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
impl Palette {
    pub fn theme(&self, light: bool) -> Theme {
        let mut p = Theme::new(light);
        let bg = self.surface;
        p.bg = bg;
        p.nav = mix(bg, self.ink, 2);
        p.rail = mix(bg, self.ink, 5);
        p.panel = if light {
            mix(bg, 0xffffff, 75)
        } else {
            mix(bg, self.ink, 5)
        };
        p.line = mix(bg, self.ink, 13);
        p.hover = mix(bg, self.ink, 10);
        p.text = self.ink;
        p.sub = mix(bg, self.ink, 84);
        p.muted = mix(bg, self.ink, 69);
        p.primary = self.accent;
        p.on_primary = if ratio(p.primary, 0xffffff) >= 4.0 {
            0xffffff
        } else {
            0x101113
        };
        p.accent = if ratio(self.accent, bg) < 4.5 {
            mix(self.accent, self.ink, 30)
        } else {
            self.accent
        };
        p.active = mix(p.panel, self.accent, if light { 14 } else { 24 });
        p
    }
    pub fn preview(&self, lang: Language, chosen: bool, p: Theme) -> Div {
        let i = usize::from(lang == Language::English);
        let nav = mix(self.surface, self.ink, 6);
        let bar = |width, color| {
            div()
                .w(relative(width))
                .h(px(4.))
                .rounded_full()
                .bg(rgb(color))
        };
        let mock = row()
            .h(px(44.))
            .flex_none()
            .w_full()
            .rounded(px(6.))
            .overflow_hidden()
            .bg(rgb(self.surface))
            .border_1()
            .border_color(rgb(p.line))
            .child(
                col()
                    .w(relative(0.28))
                    .h_full()
                    .p(px(6.))
                    .gap(px(4.))
                    .bg(rgb(nav))
                    .child(bar(0.78, self.accent))
                    .child(bar(0.62, mix(nav, self.ink, 26)))
                    .child(bar(0.70, mix(nav, self.ink, 16))),
            )
            .child(
                col()
                    .flex_1()
                    .h_full()
                    .px(px(8.))
                    .py(px(7.))
                    .gap(px(4.))
                    .child(bar(0.58, mix(self.surface, self.ink, 74)))
                    .child(bar(0.82, mix(self.surface, self.ink, 29)))
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(24.))
                            .h(px(7.))
                            .rounded_full()
                            .bg(rgb(self.accent)),
                    ),
            );
        col()
            .gap(px(3.))
            .child(mock)
            .child(
                row()
                    .mt(px(4.))
                    .gap(px(4.))
                    .child(
                        text(self.name[i], 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .when(chosen, |el| {
                        el.child(
                            row()
                                .size(px(17.))
                                .flex_none()
                                .justify_center()
                                .bg(rgb(p.primary))
                                .rounded_full()
                                .child(icon(CHECK, 12., p.on_primary)),
                        )
                    }),
            )
            .child(text(self.description[i], 12., p.muted).line_height(gpui::rems(18. / 16.)))
    }
}

#[test]
fn every_pair_has_a_legible_preview_and_distinct_controls() {
    for (light, choices) in [(true, &LIGHT), (false, &DARK)] {
        for c in choices {
            let p = c.theme(light);
            assert!(ratio(p.text, p.panel) > 5.);
            assert!(ratio(p.primary, p.on_primary) > 3.9, "{}", c.name[1]);
            assert_ne!(p.panel, p.hover);
            assert_ne!(p.active, p.bg);
        }
    }
}
