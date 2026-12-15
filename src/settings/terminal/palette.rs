//! 主题预览和实际绘制共用一份颜色解析。仅覆盖默认 16 色，不重映射应用指定的真彩色或 256 色索引。
use super::Appearance;
use crate::settings::palettes::{DARK, LIGHT, mix};
use crate::terminal;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    Cool,
    Warm,
    Nature,
    Soft,
    Contrast,
    Office,
}
use Group::*;

pub(super) struct Preset {
    pub name: &'static str,
    pub group: Group,
    pub light: bool,
    pub background: u32,
    pub foreground: u32,
    colors: [u32; 6],
}

// 每款定义底色、字色和六个有彩 ANSI 基色；高亮、黑白、光标与选区由同一套对比规则生成。
const fn scheme(
    name: &'static str,
    group: Group,
    background: u32,
    foreground: u32,
    colors: [u32; 6],
) -> Preset {
    Preset {
        name,
        group,
        light: background > 0xaaaaaa,
        background,
        foreground,
        colors,
    }
}

// 前四个名称与顺序保留 1.3.4 已有的背景选项，新增主题按名称保存，不持久化数组下标。
#[rustfmt::skip]
pub(super) const PRESETS: &[Preset] = &[
    scheme("One Dark", Cool, terminal::BG, terminal::FG, [0xff838c,0x83dfaa,0xffd38b,0x83b6ff,0xca9cfe,0x61d8d4]),
    scheme("Midnight", Cool, 0x0d1117,0xd3dced,[0xff798e,0x65d39e,0xeac475,0x68a5ff,0xcaa3fa,0x57d1dc]),
    scheme("Violet", Soft, 0x16141e,0xeee6ff,[0xff8595,0xb9ef8e,0xffce89,0x95b6ff,0xe797ff,0x82d7e2]),
    scheme("Solarized Dark", Cool, 0x002b36,0xa3babe,[0xec6761,0xa9bf37,0xd8aa28,0x4da6e4,0xce78bc,0x40b2a8]),
    scheme("Code Midnight", Cool, 0x1f1f1f,0xd4d4d4,[0xf48771,0x7ac994,0xe1cd77,0x75beff,0xcb92cf,0x4ec9b0]),
    scheme("Nord Frost", Cool, 0x2e3440,0xe5e9f0,[0xdc8592,0xa3be8c,0xebcb8b,0x96bcec,0xc996bd,0x88c0d0]),
    scheme("Windows Terminal One Half Dark", Cool, 0x282c34,0xdcdfe4,[0xe56c75,0x98c379,0xe5c07b,0x61afef,0xc678dd,0x56b6c2]),
    scheme("Windows Terminal Campbell PowerShell", Cool, 0x012456,0xe2e2e2,[0xff7979,0x77e69a,0xf3db69,0x7cafee,0xeb9ada,0x63cddd]),
    scheme("Tokyo Night Dark", Cool, 0x1a1b26,0xc0caf5,[0xf7768e,0x9ece6a,0xe0af68,0x7aa2f7,0xbb9af7,0x7dcfff]),
    scheme("Tokyo Night Storm", Cool, 0x24283b,0xd1daff,[0xff86a2,0xa3d97a,0xebbd72,0x88b5ff,0xceabff,0x83dbfb]),
    scheme("Investment Platform Dark", Cool, 0x0f172a,0xe2e8f0,[0xfb7185,0x34d399,0xfbbf24,0x60a5fa,0xc4b5fd,0x22d3ee]),
    scheme("Nord", Cool, 0x303642,0xd8dee9,[0xd87a85,0xa3be8c,0xebcb8b,0x8ca8d0,0xb48ead,0x8fbcbb]),
    scheme("GitHub Dark", Cool, 0x0d1117,0xe6edf3,[0xff7b72,0x7ee787,0xe3b341,0x79c0ff,0xd2a8ff,0x56d4dd]),
    scheme("Night Owl", Cool, 0x011627,0xd6deeb,[0xff6363,0xaddb67,0xffcb6b,0x82aaff,0xc792ea,0x89ddff]),
    scheme("Nightfox", Cool, 0x192330,0xcdcecf,[0xd47280,0x81b29a,0xdbc074,0x719cd6,0x9d79d6,0x63cdcf]),
    scheme("Oceanic Next", Cool, 0x1b2b34,0xc0c5ce,[0xec646e,0x99c794,0xfac863,0x6699cc,0xc594c5,0x5fb3b3]),
    scheme("Tomorrow Night", Cool, 0x1d1f21,0xc5c8c6,[0xd77a74,0xb5bd68,0xf0c674,0x81a2be,0xb294bb,0x8abeb7]),
    scheme("Graphite Red Dark", Warm, 0x201e1e,0xe6dfdb,[0xff8070,0x8fc59f,0xeac173,0x8cbbf2,0xce95b3,0x6bc4c0]),
    scheme("Gruvbox Dark", Warm, 0x282828,0xebdbb2,[0xfb4934,0xb8bb26,0xfabd2f,0x83a598,0xd3869b,0x8ec07c]),
    scheme("Gruvbox Material Hard Dark", Warm, 0x1d2021,0xd4be98,[0xea6962,0xa9b665,0xd8a657,0x7daea3,0xd3869b,0x89b482]),
    scheme("Kanagawa Wave", Warm, 0x1f1f28,0xdcd7ba,[0xe82424,0x98bb6c,0xe6c384,0x7e9cd8,0x957fb8,0x7fb4ca]),
    scheme("Ayu Dark", Warm, 0x0b0e14,0xbfbdb6,[0xf07178,0xaad94c,0xffb454,0x59c2ff,0xd2a6ff,0x95e6cb]),
    scheme("Ayu Mirage", Warm, 0x1f2430,0xcbccc6,[0xff6666,0xbae67e,0xffd580,0x73d0ff,0xd4bfff,0x95e6cb]),
    scheme("Forest Night Dark", Nature, 0x101b16,0xe0ebe5,[0xed807c,0x76d29b,0xe4c36c,0x76b4e8,0xc79ee8,0x65d5cc]),
    scheme("Everforest Dark", Nature, 0x2d353b,0xd3c6aa,[0xe67e80,0xa7c080,0xdbbc7f,0x7fbbb3,0xd699b6,0x83c092]),
    scheme("Zenburn", Nature, 0x3f3f3f,0xdcdccc,[0xcc9393,0x7f9f7f,0xf0dfaf,0x8cd0d3,0xdc8cc3,0x93e0e3]),
    scheme("Kanagawa Dragon", Nature, 0x181616,0xc5c9c5,[0xc4746e,0x8a9a7b,0xc4b28a,0x8ba4b0,0xa292a3,0x8ea4a2]),
    scheme("Dracula", Soft, 0x282a36,0xf8f8f2,[0xff6868,0x50fa7b,0xf1fa8c,0x8be9fd,0xff79c6,0x92eef5]),
    scheme("Catppuccin Mocha", Soft, 0x1e1e2e,0xcdd6f4,[0xf38ba8,0xa6e3a1,0xf9e2af,0x89b4fa,0xcba6f7,0x94e2d5]),
    scheme("Catppuccin Macchiato", Soft, 0x24273a,0xcad3f5,[0xed8796,0xa6da95,0xeed49f,0x8aadf4,0xc6a0f6,0x8bd5ca]),
    scheme("Catppuccin Frappé", Soft, 0x303446,0xc6d0f5,[0xe78284,0xa6d189,0xe5c890,0x8caaee,0xca9ee6,0x81c8be]),
    scheme("Rosé Pine", Soft, 0x191724,0xe0def4,[0xeb6f92,0x9ccfd8,0xf6c177,0x6fa2b7,0xc4a7e7,0xebbcba]),
    scheme("Rosé Pine Moon", Soft, 0x232136,0xe0def4,[0xeb6f92,0x9ccfd8,0xf6c177,0x79a5bd,0xc4a7e7,0xea9a97]),
    scheme("Rosé Moon", Soft, 0x242136,0xf3e5ef,[0xf48ba9,0x9ed4c5,0xf6c177,0x8dc1df,0xc4a7e7,0xebbcba]),
    scheme("Material Palenight", Soft, 0x292d3e,0xd9deee,[0xf07178,0xc3e88d,0xffcb6b,0x82aaff,0xc792ea,0x89ddff]),
    scheme("Windows Terminal Campbell", Contrast, 0x0c0c0c,0xcccccc,[0xe74856,0x16c60c,0xf9f1a5,0x3b78ff,0xb4009e,0x61d6d6]),
    scheme("Windows Terminal Vintage", Contrast, 0x000000,0xc0c0c0,[0xff4444,0x00cc00,0xeeee00,0x4444ff,0xfb44ff,0x00cccc]),
    scheme("Windows Terminal Tango Dark", Contrast, 0x202020,0xeeeeec,[0xef2929,0x8ae234,0xfce94f,0x729fcf,0xad7fa8,0x34e2e2]),
    scheme("Monokai", Contrast, 0x272822,0xf8f8f2,[0xf92672,0xa6e22e,0xe6db74,0x66d9ef,0xae81ff,0x66d9ef]),
    scheme("Codex Dark", Contrast, 0x15171a,0xeceff3,[0xff7585,0x6ee7b7,0xfde68a,0x60a5fa,0xe1bcff,0x67e8f9]),
    scheme("Gruber Darker", Contrast, 0x181818,0xe4e4ef,[0xff5242,0x73c936,0xffdd33,0x96a6c8,0x9e95c7,0x95a99f]),
    scheme("Carbonfox", Contrast, 0x161616,0xf2f4f8,[0xee5396,0x25be6a,0x08bdba,0x78a9ff,0xbe95ff,0x33b1ff]),
    scheme("Cobalt2", Contrast, 0x193549,0xffffff,[0xff628c,0x3ad900,0xffc600,0x80bafa,0xfb94ff,0x80ffbb]),
    scheme("Wombat", Contrast, 0x242424,0xe3e0d7,[0xff8973,0xc6e77d,0xffd479,0x88b8f6,0xe994ba,0x95d4b8]),
    scheme("Code Daylight", Office, 0xffffff,0x24292f,[0xa32121,0x147441,0x936211,0x035db2,0x8d3274,0x066773]),
    scheme("Nord Snow", Office, 0xeceff4,0x2e3440,[0xa33f50,0x376448,0x835c22,0x33598a,0x7c4679,0x28666a]),
    scheme("Windows Terminal One Half Light", Office, 0xfafafa,0x383a42,[0xba3e48,0x45701c,0x966600,0x3265bb,0x99449b,0x0b7078]),
    scheme("Windows Terminal Tango Light", Office, 0xeeeeec,0x2e3436,[0xb42020,0x4e7500,0x835700,0x274477,0x754672,0x006368]),
    scheme("Tokyo Night Light", Office, 0xe1e2e7,0x343b58,[0x8c4351,0x385f0d,0x805306,0x34548a,0x5a3e8e,0x0f6070]),
    scheme("Warm Paper Light", Office, 0xfffaf0,0x45372a,[0xae392f,0x397446,0x8a5a00,0x325ea1,0x894768,0x006d71]),
    scheme("Ink Red Light", Office, 0xfff5f3,0x392022,[0xad2626,0x337151,0x8c5510,0x325ea5,0x8f3c69,0x036e77]),
    scheme("SaaS Analytics Dashboard Light", Office, 0xf6f8fc,0x1f2937,[0xb52b36,0x10774d,0x936000,0x1d4ed8,0x7839a5,0x0a7585]),
    scheme("Nord Light", Office, 0xe5e9f0,0x2e3440,[0x9a2939,0x3c6535,0x865315,0x304e78,0x743672,0x1b595a]),
    scheme("Solarized Light", Office, 0xfdf6e3,0x475a60,[0xbe322c,0x516b00,0x855a00,0x1d61ab,0x9c3662,0x12716b]),
    scheme("GitHub Light", Office, 0xffffff,0x24292f,[0xcf222e,0x116329,0x835500,0x0969da,0x8250df,0x1b7c83]),
    scheme("Dawnfox", Office, 0xfaf4ed,0x575279,[0xa63446,0x396339,0x8c571e,0x30588c,0x854a7e,0x156267]),
    scheme("Ayu Light", Office, 0xfcfcfc,0x323f43,[0xb83b3b,0x458000,0x9d600a,0x126eb8,0x8040a2,0x117264]),
    scheme("One Light", Office, 0xfafafa,0x383a42,[0xc62d39,0x487424,0x946000,0x2365b5,0x913d9c,0x006c73]),
    scheme("Cream Green Light", Nature, 0xf6faef,0x1c3830,[0xaf332f,0x1d723a,0x8a5d21,0x345a94,0x814480,0x036c67]),
    scheme("Everforest Light", Nature, 0xfdf6e3,0x434c45,[0xba3f33,0x4d722d,0x916100,0x2d6092,0x963b70,0x126555]),
    scheme("Catppuccin Latte", Soft, 0xeff1f5,0x4c4f69,[0xd20f39,0x37750d,0x96600a,0x1e5bce,0x792ad0,0x0d6785]),
    scheme("Rosé Pine Dawn", Soft, 0xfaf4ed,0x575279,[0xb13254,0x236a71,0x97611d,0x286983,0x785788,0x8d4854]),
    scheme("Rosé Dawn", Warm, 0xfff5f3,0x4a3746,[0x9c3159,0x22695f,0x91591d,0x34638b,0x785488,0x146068]),
    scheme("Gruvbox Light", Warm, 0xfbf1c7,0x3c3836,[0x9d0006,0x646e00,0x985500,0x076678,0x8f3f71,0x316044]),
    scheme("Gruvbox Material Hard Light", Warm, 0xf9f5d7,0x4f4639,[0xac271b,0x67731a,0x8c5e0f,0x275f73,0x86355f,0x286547]),
];

#[derive(Clone, Copy)]
pub(crate) struct TerminalPalette {
    pub background: u32,
    pub foreground: u32,
    pub cursor: u32,
    pub selection: u32,
    pub ansi: [u32; 16],
}

// 与通用设置的配色顺序一致。跟随应用时不写回独立的主题名，切换应用主题后立即重算。
const FOLLOW_LIGHT: [&str; LIGHT.len()] = [
    "Code Daylight",
    "Nord Snow",
    "Rosé Dawn",
    "Warm Paper Light",
    "Cream Green Light",
    "Ink Red Light",
    "Cream Green Light",
    "SaaS Analytics Dashboard Light",
    "GitHub Light",
    "GitHub Light",
    "Warm Paper Light",
    "GitHub Light",
];
const FOLLOW_DARK: [&str; DARK.len()] = [
    "Code Midnight",
    "Nord Frost",
    "Rosé Moon",
    "Codex Dark",
    "Forest Night Dark",
    "Graphite Red Dark",
    "Investment Platform Dark",
    "GitHub Dark",
    "Catppuccin Mocha",
    "Forest Night Dark",
    "Dracula",
    "Carbonfox",
];

impl Preset {
    pub fn palette(&self) -> TerminalPalette {
        let mut ansi = [0; 16];
        ansi[0] = if self.light {
            0x222222
        } else {
            mix(self.background, 0, 32)
        };
        ansi[7] = self.foreground;
        ansi[1..7].copy_from_slice(&self.colors);
        for i in 0..8 {
            ansi[8 + i] = mix(ansi[i], if self.light { 0 } else { 0xffffff }, 22);
        }
        ansi[8] = mix(self.foreground, self.background, 40);
        let cursor = if self.name == "One Dark" {
            0xff9885
        } else {
            self.colors[3]
        };
        TerminalPalette {
            background: self.background,
            foreground: self.foreground,
            cursor,
            selection: mix(self.background, self.colors[3], 38),
            ansi,
        }
    }
}

impl Appearance {
    pub(super) fn terminal_preset(&self, light: bool) -> &'static Preset {
        let selected = if self.terminal.follow {
            Some(if light {
                FOLLOW_LIGHT[self.general.light]
            } else {
                FOLLOW_DARK[self.general.dark]
            })
        } else {
            self.terminal.preset.as_deref()
        };
        selected
            .and_then(|name| PRESETS.iter().find(|t| t.name == name))
            .unwrap_or(&PRESETS[self.palette])
    }

    pub(crate) fn terminal_palette(&self, light: bool) -> TerminalPalette {
        let mut palette = self.terminal_preset(light).palette();
        // 保留旧 v7 仅选过背景的 ANSI、选区和光标，不把迁移当作一次显式换肤。
        if self.terminal.preset.is_none() && !self.terminal.follow {
            palette.ansi = std::array::from_fn(terminal::indexed);
            palette.selection = 0x305976;
            palette.cursor = 0xff9885;
            palette.foreground = terminal::FG;
        }
        for (target, choice) in [
            (&mut palette.foreground, self.terminal.foreground),
            (&mut palette.cursor, self.terminal.cursor),
            (&mut palette.background, self.terminal.background),
        ] {
            if let Some(value) = choice {
                *target = value;
            }
        }
        palette
    }
}

#[test]
fn terminal_follows_each_app_palette_and_appropriate_tone() {
    let mut appearance = Appearance::default();
    appearance.terminal.follow = true;
    for (light, names) in [
        (true, FOLLOW_LIGHT.as_slice()),
        (false, FOLLOW_DARK.as_slice()),
    ] {
        for (index, &name) in names.iter().enumerate() {
            if light {
                appearance.general.light = index;
            } else {
                appearance.general.dark = index;
            }
            let preset = appearance.terminal_preset(light);
            assert_eq!(preset.name, name);
            assert_eq!(preset.light, light);
        }
    }
}
