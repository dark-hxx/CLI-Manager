//! Workspace colors are independent of the PTY's ANSI table.
use crate::{model::Language, style::*};
use gpui::{Div, FontWeight, div, prelude::*, px, relative, rgb};

enum Layers {
    Paired { low: u32, label: u32 },
    Standard,
    Investment,
    Flat { low: u32, intensity: [u32; 3] },
}

pub(super) struct Palette {
    name: [&'static str; 2],
    description: [&'static str; 2],
    surfaces: [u32; 3],
    text: [u32; 3],
    accents: [u32; 2],
    border_and_status: [u32; 3],
    layers: Layers,
}
const fn palette(
    name: [&'static str; 2],
    description: [&'static str; 2],
    surfaces: [u32; 3],
    text: [u32; 3],
    accents: [u32; 2],
    border_and_status: [u32; 3],
    layers: Layers,
) -> Palette {
    Palette {
        name,
        description,
        surfaces,
        text,
        accents,
        border_and_status,
        layers,
    }
}
#[rustfmt::skip]
pub(super) const DARK: [Palette; 12] = [
    palette(
        ["Code 深空", "Code Midnight"],
        ["中性炭灰，清晰的代码蓝", "Charcoal with clear blue accents"],
        [0x1f1f1f, 0x252526, 0x303033], [0xe3e3e3, 0xc5c5c5, 0xa3a3a3],
        [0x75bfff, 0xa3d5ff], [0x424247, 0xf48771, 0x89d185],
        Layers::Paired { low: 0x252526, label: 0x142438 },
    ),
    palette(
        ["Nord 极夜", "Nord Frost"],
        ["蓝灰层次与冰青色高光", "Frosted blue and polar cyan"],
        [0x2e3440, 0x353d4b, 0x3b4352], [0xeceff4, 0xd8dee9, 0xacb6c6],
        [0x88c0d0, 0xa8d6e2], [0x515d70, 0xe58c94, 0xa3be8c],
        Layers::Paired { low: 0x353d4b, label: 0x253141 },
    ),
    palette(
        ["Rosé 松月", "Rosé Moon"],
        ["柔和的紫灰与浅玫瑰色", "Muted violet and soft rose"],
        [0x232136, 0x2a273f, 0x343049], [0xe0def4, 0xc9c4df, 0xaaa3bf],
        [0xebbcba, 0xf4d2ce], [0x504a66, 0xeb8fa7, 0xadd1b0],
        Layers::Paired { low: 0x2a273f, label: 0x302537 },
    ),
    palette(
        ["夜靛蓝", "Night Indigo"],
        ["深夜靛蓝，冷色点缀", "Midnight blue with cool highlights"],
        [0x1a1b26, 0x24283b, 0x1f2335], [0xc0caf5, 0xbec8ef, 0x7c89bd],
        [0x7aa2f7, 0x89b4fa], [0x3b4261, 0xf7768e, 0x9ece6a], Layers::Standard,
    ),
    palette(
        ["森林夜", "Forest Night"],
        ["深林绿底，柔和低亮度", "Quiet, low-light greens"],
        [0x111714, 0x18211c, 0x1f2a24], [0xd8e5dc, 0xc6d8cd, 0x8ea79a],
        [0x52a36e, 0x66b783], [0x314238, 0xdc6e74, 0x6bc28f], Layers::Standard,
    ),
    palette(
        ["石墨红", "Graphite Red"],
        ["中性黑灰，朱红强调", "Warm graphite with vermilion"],
        [0x171616, 0x221f1f, 0x2a2626], [0xe6dfdb, 0xd2c7c1, 0xa79a95],
        [0xc95b4a, 0xd87060], [0x3c3434, 0xe06a6a, 0x64b487], Layers::Standard,
    ),
    palette(
        ["Investment Platform", "Investment Platform"],
        ["深海军蓝与琥珀金", "Navy surfaces with amber accents"],
        [0x0f172a, 0x111c31, 0x172033], [0xf8fafc, 0xdbe7f5, 0x94a3b8],
        [0xf59e0b, 0xfbbf24], [0x334155, 0xf87171, 0x34d399], Layers::Investment,
    ),
    palette(
        ["GitHub Dark", "GitHub Dark"],
        ["中性深灰，明亮蓝色强调", "Neutral slate with bright blue"],
        [0x24292f, 0x2d333b, 0x373e47], [0xf0f3f6, 0xc9d1d9, 0x8b949e],
        [0x58a6ff, 0x79c0ff], [0x444c56, 0xff7b72, 0x3fb950], Layers::Standard,
    ),
    palette(
        ["Catppuccin Mocha", "Catppuccin Mocha"],
        ["柔和紫黑，淡蓝高光", "Mocha with pastel blue"],
        [0x1e1e2e, 0x242438, 0x313244], [0xcdd6f4, 0xbac2de, 0x9399b2],
        [0x89b4fa, 0xb4befe], [0x45475a, 0xf38ba8, 0xa6e3a1], Layers::Standard,
    ),
    palette(
        ["终端监控绿", "Terminal Green"],
        ["近黑底色，荧光绿强调", "Near black with electric green"],
        [0x0a0a0a, 0x151515, 0x1d1d1d], [0xe2e2e2, 0xc8c8c8, 0x8a8a8a],
        [0x3dd68c, 0x54e39e], [0x262626, 0xf25e5e, 0x3dd68c], Layers::Standard,
    ),
    palette(
        ["Dracula Purple", "Dracula Purple"],
        ["深紫灰与明亮薰衣草色", "Dark violet with lavender"],
        [0x282a36, 0x343746, 0x44475a], [0xf8f8f2, 0xe6e6dc, 0x98a4c8],
        [0xbd93f9, 0xd6acff], [0x6272a4, 0xff5555, 0x50fa7b], Layers::Standard,
    ),
    palette(
        ["Carbon Black", "Carbon Black"],
        ["碳黑底色，高对比蓝紫", "Carbon with cool blue accents"],
        [0x161616, 0x252525, 0x353535], [0xf2f4f8, 0xdfe3ea, 0x8d8f94],
        [0x78a9ff, 0x8cb6ff], [0x484848, 0xee5396, 0x25be6a], Layers::Standard,
    ),
];
#[rustfmt::skip]
pub(super) const LIGHT: [Palette; 12] = [
    palette(
        ["Code 晴昼", "Code Daylight"],
        ["冷白底色，清爽代码蓝", "Soft white with editor blue"],
        [0xf5f7fa, 0xffffff, 0xe9edf2], [0x24292f, 0x414c59, 0x535e6b],
        [0x0969da, 0x0755b1], [0xccd3dc, 0xb42332, 0x246b36],
        Layers::Paired { low: 0xf0f3f7, label: 0xffffff },
    ),
    palette(
        ["Nord 雪原", "Nord Snow"],
        ["冷调雪白与蓝灰", "Snow and blue slate"],
        [0xeceff4, 0xf8fafc, 0xe2e7ee], [0x2e3440, 0x434c5e, 0x536176],
        [0x356779, 0x285363], [0xc6ceda, 0xa13948, 0x3b6539],
        Layers::Paired { low: 0xeceff4, label: 0xffffff },
    ),
    palette(
        ["Rosé 晨曦", "Rosé Dawn"],
        ["暖底色与干玫瑰色", "Warm dawn with dusty rose"],
        [0xfaf4ed, 0xfffaf3, 0xf0e7df], [0x464261, 0x605b76, 0x6b627d],
        [0x96506b, 0x7e4058], [0xd9cbc7, 0xa33c58, 0x466b50],
        Layers::Paired { low: 0xf6eee6, label: 0xffffff },
    ),
    palette(
        ["暖米纸", "Warm Paper"],
        ["浅米纸面，赭石强调", "Parchment and ochre"],
        [0xf9f9fb, 0xf2f4f6, 0xe6e8ec], [0x2e3336, 0x4b5156, 0x5b6063],
        [0xc46a2d, 0xd17a40], [0xaeb2b6, 0xc0323c, 0x2f8f62], Layers::Standard,
    ),
    palette(
        ["奶油绿", "Cream Green"],
        ["柔和米白与草木绿", "Cream and leaf green"],
        [0xf7faf7, 0xeff4ef, 0xe2e8e2], [0x25302a, 0x425148, 0x5f6c66],
        [0x3f7a4f, 0x4f8d60], [0xb1bab4, 0xbe454f, 0x2d8a5f], Layers::Standard,
    ),
    palette(
        ["黑白朱砂", "Ink Red"],
        ["素色纸面，朱砂点缀", "Black ink and cinnabar"],
        [0xf7f6f4, 0xf0efec, 0xe7e5e0], [0x1f1f1c, 0x494943, 0x7b7b72],
        [0xc43d2f, 0xd14f41], [0xb9b4aa, 0xb63a3a, 0x2b8a5a], Layers::Standard,
    ),
    palette(
        ["翡翠雾", "Emerald Mist"],
        ["清透白底与翡翠绿", "Mist with fresh emerald"],
        [0xfbfdfc, 0xf1f5f3, 0xe6ece9], [0x18211d, 0x3c4742, 0x687570],
        [0x039d74, 0x0bb085], [0xd3dcd8, 0xc0323c, 0x2f8f62], Layers::Standard,
    ),
    palette(
        ["SaaS Dashboard", "SaaS Dashboard"],
        ["冷白背景与高亮蓝", "Ice white and bright blue"],
        [0xf8fafc, 0xedf3fa, 0xe2eaf4], [0x1e293b, 0x334155, 0x64748b],
        [0x2563eb, 0x3b82f6], [0xd6e0ea, 0xdc2626, 0x0f766e],
        Layers::Flat { low: 0xf1f5fa, intensity: [16, 16, 38] },
    ),
    palette(
        ["Apple Pure", "Apple Pure"],
        ["纯白与明亮的蓝色", "Pure white and blue"],
        [0xffffff, 0xf5f5f7, 0xebebf0], [0x1d1d1f, 0x424245, 0x6e6e73],
        [0x007aff, 0x0a84ff], [0xd2d2d7, 0xff3b30, 0x34c759],
        Layers::Flat { low: 0xf3f3f6, intensity: [12, 14, 30] },
    ),
    palette(
        ["Apple Mist", "Apple Mist"],
        ["雾灰衬底，浅蓝强调", "Pearl gray with cool blue"],
        [0xfcfcfd, 0xf2f4f7, 0xe8ebef], [0x1c1f23, 0x40454c, 0x6b7179],
        [0x0672e7, 0x0563ce], [0xdbdfe5, 0xe5484d, 0x2db573],
        Layers::Flat { low: 0xf1f4f8, intensity: [12, 14, 30] },
    ),
    palette(
        ["Apple Warm", "Apple Warm"],
        ["暖白衬底，橙色强调", "Warm white and orange"],
        [0xfdfcf9, 0xf6f3ed, 0xeeeae1], [0x1f1d1a, 0x4a4640, 0x74706a],
        [0xff9f0a, 0xffaf2e], [0xe1ddd3, 0xd9402b, 0x2f9e6d],
        Layers::Flat { low: 0xf4f1ea, intensity: [12, 14, 30] },
    ),
    palette(
        ["Apple Mono", "Apple Mono"],
        ["黑白灰阶，极简对比", "Minimal grayscale contrast"],
        [0xffffff, 0xf7f7f8, 0xededef], [0x0f0f10, 0x3a3a3c, 0x8a8a8e],
        [0x1d1d1f, 0x2c2c2e], [0xd6d6da, 0xc83a30, 0x2f8f5e],
        Layers::Flat { low: 0xf3f3f5, intensity: [10, 12, 30] },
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
        let [bg, secondary, tertiary] = self.surfaces;
        let [text, sub, muted] = self.text;
        let [primary, primary_hover] = self.accents;
        let [line, red, green] = self.border_and_status;
        let mut theme = Theme {
            bg,
            text,
            sub,
            muted,
            primary,
            primary_hover,
            line,
            red,
            green,
            accent: if ratio(primary, bg) < 4.5 {
                mix(primary, text, 30)
            } else {
                primary
            },
            on_primary: if ratio(primary, 0xffffff) >= 4.0 {
                0xffffff
            } else {
                0x101113
            },
            ..Theme::new(light)
        };
        let (hover_base, press_base, intensity) = match self.layers {
            Layers::Paired { low, label } => {
                theme.panel = secondary;
                theme.rail = low;
                theme.nav = tertiary;
                theme.raised = tertiary;
                theme.on_primary = label;
                (secondary, secondary, [8, 14, 16])
            }
            Layers::Standard if light => {
                theme.panel = 0xffffff;
                theme.rail = mix(secondary, 0xffffff, 5);
                theme.nav = mix(tertiary, line, 8);
                theme.raised = mix(tertiary, line, 24);
                (theme.raised, theme.raised, [16, 26, 40])
            }
            Layers::Standard => {
                theme.panel = mix(bg, 0, 12);
                theme.rail = secondary;
                theme.nav = tertiary;
                theme.raised = mix(secondary, line, 22);
                (theme.nav, theme.raised, [16, 12, 28])
            }
            Layers::Investment => {
                theme.panel = mix(bg, 0x020617, 12);
                theme.rail = mix(secondary, 0x0b1120, 10);
                theme.nav = mix(tertiary, 0x0f172a, 8);
                theme.raised = mix(tertiary, line, 30);
                (theme.nav, theme.raised, [22, 26, 42])
            }
            Layers::Flat { low, intensity } => {
                theme.panel = 0xffffff;
                theme.rail = low;
                theme.nav = secondary;
                theme.raised = tertiary;
                (theme.nav, theme.raised, intensity)
            }
        };
        let [hover, pressed, selected] = intensity;
        theme.hover = mix(hover_base, primary, hover);
        theme.pressed = mix(press_base, primary, pressed);
        theme.active = mix(press_base, primary, selected);
        theme
    }
    pub fn preview(&self, lang: Language, light: bool, chosen: bool, p: Theme) -> Div {
        let i = usize::from(lang == Language::English);
        let preview = self.theme(light);
        let nav = preview.panel;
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
            .bg(rgb(preview.bg))
            .border_1()
            .border_color(rgb(p.line))
            .child(
                col()
                    .w(relative(0.28))
                    .h_full()
                    .p(px(6.))
                    .gap(px(4.))
                    .bg(rgb(nav))
                    .child(bar(0.78, preview.primary))
                    .child(bar(0.62, preview.line))
                    .child(bar(0.70, preview.raised)),
            )
            .child(
                col()
                    .flex_1()
                    .h_full()
                    .px(px(8.))
                    .py(px(7.))
                    .gap(px(4.))
                    .child(bar(0.58, preview.sub))
                    .child(bar(0.82, preview.line))
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(24.))
                            .h(px(7.))
                            .rounded_full()
                            .bg(rgb(preview.primary)),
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
fn code_daylight_chrome_and_midnight_use_paired_surfaces() {
    let daylight = LIGHT[0].theme(true);
    assert_eq!(daylight.panel, 0xffffff);
    assert_eq!(mix(daylight.panel, daylight.line, 24), 0xf3f4f7);
    assert_eq!(mix(daylight.panel, daylight.rail, 82), 0xf3f5f8);
    assert_eq!(daylight.raised, 0xe9edf2);
    assert_eq!(daylight.primary_hover, 0x0755b1);
    let midnight = DARK[0].theme(false);
    assert_eq!(midnight.rail, 0x252526);
    assert_eq!(midnight.raised, 0x303033);
    assert_eq!(midnight.on_primary, 0x142438);
}

#[test]
fn apple_mist_keeps_white_button_labels_in_both_states() {
    let p = LIGHT[9].theme(true);
    assert_eq!(p.on_primary, 0xffffff);
    for fill in [p.primary, p.primary_hover] {
        assert!(ratio(fill, p.on_primary) >= 4.5);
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
            assert_ne!(p.hover, p.pressed);
            assert_ne!(p.pressed, p.active);
            assert_ne!(p.primary, p.primary_hover);
            assert_ne!(p.active, p.bg);
            let over = |base, rgba: u32| mix(base, rgba >> 8, (rgba & 255) * 100 / 255);
            for surface in [p.bg, p.rail, p.panel, p.raised] {
                let [track, thumb] = p.segment_colors();
                let track = over(surface, track);
                let thumb = over(track, thumb);
                assert!(ratio(track, surface) > 1.05, "{}", c.name[1]);
                assert!(ratio(track, thumb) > 1.1, "{}", c.name[1]);
                assert!(ratio(p.text, thumb) > 4.5, "{}", c.name[1]);
                assert!(ratio(p.sub, track) > 4., "{}", c.name[1]);
            }
        }
    }
}
