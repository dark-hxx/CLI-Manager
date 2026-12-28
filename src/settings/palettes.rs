//! 颜色混合与对比度。主题本身见 `themes.rs`。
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
