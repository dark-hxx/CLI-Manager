pub(crate) mod bridge;
pub(crate) mod cli_config;
pub(crate) mod credentials;
pub(crate) mod extensions;
pub(crate) mod file_clipboard;
pub(crate) mod files;
pub(crate) mod notifications;
pub(crate) mod online;
pub(crate) mod paths;
pub(crate) mod recovery;
pub(crate) mod shell;

use crate::model::Language;
use objc2_foundation::NSLocale;

// Keep the legacy font indices; explicit face names still take priority.
pub(crate) const UI_FONTS: [&str; 3] = [".SystemUIFont", "PingFang SC", "Arial"];
pub(crate) const MONO_FONTS: [&str; 3] = ["Menlo", "Monaco", "Courier New"];

pub(crate) fn system_language() -> Language {
    NSLocale::preferredLanguages()
        .firstObject()
        .map_or(Language::English, |tag| language_for_tag(&tag.to_string()))
}

fn language_for_tag(tag: &str) -> Language {
    if tag
        .split(['-', '_'])
        .next()
        .is_some_and(|code| code.eq_ignore_ascii_case("zh"))
    {
        Language::Chinese
    } else {
        Language::English
    }
}

#[test]
fn default_faces_and_language_are_available_on_mac() {
    let appearance = crate::settings::Appearance::default();
    assert_eq!(appearance.ui_font(), ".SystemUIFont");
    assert_eq!(appearance.mono_font(), "Menlo");
    assert!(matches!(
        system_language(),
        Language::English | Language::Chinese
    ));
}

#[test]
fn language_uses_the_primary_language_not_the_region() {
    for tag in ["zh", "zh-Hans-CN", "zh-Hant-TW", "ZH_HK"] {
        assert_eq!(language_for_tag(tag), Language::Chinese);
    }
    for tag in ["en-CN", "ja-JP", ""] {
        assert_eq!(language_for_tag(tag), Language::English);
    }
}
