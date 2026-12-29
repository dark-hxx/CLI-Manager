//! Antigravity CLI 的蜂后，32×20 格，每格一个颜色，翅膀半透明。由 Tap Code 的
//! `antigravity{,-step,-hello}.svg` 逐格转换；素材属于 Google，见 `assets/THIRD-PARTY.txt`。

/// 身体从这里开始，左边与上边是留白、翅膀和 Z。
pub(super) const LEFT: f32 = 8.;
pub(super) const TOP: f32 = 10.;
pub(super) const ROWS: usize = 20;
/// 头顶所在的行，更上面只有翅膀和睡着时的 Z。
pub(super) const HEAD: usize = 8;
pub(super) const OUTLINE: u32 = 0x451c1eff;
/// 头边小图的颜色，深浅背景上都看得清。
pub(super) const HONEY: u32 = 0xc98a2b;

/// 字母对应的颜色，末两位是不透明度。
pub(super) fn ink(cell: u8) -> Option<u32> {
    Some(match cell {
        b'a' => 0xb1502fff,
        b'b' => 0x451c1eff,
        b'c' => 0xe9c349ff,
        b'd' => 0xf8e081ff,
        b'e' => 0x221116ff,
        b'f' => 0x392423ff,
        b'g' => 0x8ca0c0e6,
        b'h' => 0x5c4a3dff,
        b'i' => 0xffe9a6ff,
        b'j' => 0xfef5cdff,
        b'k' => 0xffffffb8,
        b'l' => 0x8c90a6ff,
        b'm' => 0x8593b0ff,
        b'n' => 0xc98a2bff,
        b'o' => 0xf7ce5bff,
        b'p' => 0xe4566aff,
        b'q' => 0xffffffff,
        b'r' => 0xf1ac64ff,
        b's' => 0xf59e73ff,
        b't' => 0x95a4b4ff,
        b'u' => 0x8494b0ff,
        b'v' => 0x9098b2ff,
        _ => return None,
    })
}

/// 收着翅膀。
pub(super) const STAND: [&str; ROWS] = [
    "................................",
    "................................",
    "................................",
    "................................",
    "................................",
    "................................",
    "................................",
    "............i...................",
    "..........i.i.i.................",
    "..........noponbbabmggg.........",
    "..........aadddhhctummgg........",
    ".........addjjjhhdcffab.........",
    "........acddjddhhccffcab........",
    "........acdqedddfccffaab........",
    "........bcceecccfccfeaabbb......",
    "........brscccccfcceeaab........",
    "........bacccccffaaeeaab........",
    ".........baaaaaeeaaeeab.........",
    "..........bbaaaeeaaebb..........",
    "............bbbbbbbb............",
];

/// 扬起翅膀，飞行时与收拢交替。
pub(super) const STEP: [&str; ROWS] = [
    "................................",
    "................................",
    "................................",
    "................................",
    "..................gg............",
    ".................gqkggg.........",
    "................gkkkggkg........",
    "............i...gkkggkkg........",
    "..........i.i.i.gkg.gkg.........",
    "..........noponbmvbbgg..........",
    "..........aadddhhccfbb..........",
    ".........addjjjhhdcffab.........",
    "........acddjddhhccffcab........",
    "........acdqedddfccffaab........",
    "........bcceecccfccfeaabbb......",
    "........brscccccfcceeaab........",
    "........bacccccffaaeeaab........",
    ".........baaaaaeeaaeeab.........",
    "..........bbaaaeeaaebb..........",
    "............bbbbbbbb............",
];

/// 闭着眼，头边冒出一个 Z。
pub(super) const REST: [&str; ROWS] = [
    "................................",
    "................................",
    "................................",
    "................................",
    ".....llll.......................",
    ".......l........................",
    "......l.........................",
    ".....llll...i...................",
    "..........i.i.i.................",
    "..........noponbbabmggg.........",
    "..........aadddhhctummgg........",
    ".........addjjjhhdcffab.........",
    "........acddjddhhccffcab........",
    "........acddddddfccffaab........",
    "........bccbbcccfccfeaabbb......",
    "........brscccccfcceeaab........",
    "........bacccccffaaeeaab........",
    ".........baaaaaeeaaeeab.........",
    "..........bbaaaeeaaebb..........",
    "............bbbbbbbb............",
];
