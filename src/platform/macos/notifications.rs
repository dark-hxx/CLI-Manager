//! GPUI owns the notification center; AppKit handles Dock attention and local WAVs.
use gpui::{App, AsyncApp, SystemNotification, Window};
use objc2::{AnyThread, MainThreadMarker, rc::Retained};
use objc2_app_kit::{NSApplication, NSBeep, NSRequestUserAttentionType, NSSound};
use objc2_foundation::{NSBundle, NSData};
use std::{
    cell::RefCell,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_WAV: u64 = 8 * 1024 * 1024;

pub(crate) fn bundled() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

pub(crate) fn show(tag: &str, title: &str, message: &str, cx: &App) {
    if bundled() {
        cx.show_system_notification(SystemNotification {
            tag: tag.to_owned().into(),
            title: title.to_owned().into(),
            body: message.to_owned().into(),
            actions: vec![],
        });
    }
}

pub(crate) fn attention(window: &Window, until_focus: bool) {
    if !until_focus {
        window.request_attention();
    } else if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        if !app.isActive() {
            app.requestUserAttention(NSRequestUserAttentionType::CriticalRequest);
        }
    }
}

pub(crate) fn read_wav(path: &Path) -> Option<Vec<u8>> {
    if !path.is_absolute() || !path.extension()?.eq_ignore_ascii_case("wav") {
        return None;
    }
    let file = super::safe_fs::open(path, false, false).ok()?;
    let meta = file.metadata().ok()?;
    if !(12..=MAX_WAV).contains(&meta.len()) {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_WAV + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == meta.len() && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE")
        .then_some(bytes)
}

pub(crate) async fn play(path: Option<PathBuf>, cx: &AsyncApp) -> bool {
    let Some(path) = path else {
        NSBeep();
        return true;
    };
    // Load through a checked file handle, never hand a mutable path to AppKit.
    let Some(bytes) = cx
        .background_executor()
        .spawn(async move { read_wav(&path) })
        .await
    else {
        return false;
    };
    let Some(sound) = NSSound::initWithData(NSSound::alloc(), &NSData::with_bytes(&bytes)) else {
        return false;
    };
    thread_local! {
        static CURRENT: RefCell<Option<Retained<NSSound>>> = const { RefCell::new(None) };
    }
    CURRENT.with(|active| {
        if let Some(previous) = active.take() {
            previous.stop();
        }
        let ok = sound.play();
        if ok {
            active.replace(Some(sound));
        }
        ok
    })
}

#[test]
fn sound_uses_bounded_regular_file_not_a_link() -> std::io::Result<()> {
    use std::{fs, os::unix::fs::symlink};
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("通知.wav");
    let link = dir.path().join("alias.wav");
    fs::write(&file, b"RIFF....WAVE")?;
    assert!(read_wav(&file).is_some());
    symlink(&file, &link)?;
    assert!(read_wav(&link).is_none());
    fs::File::options()
        .write(true)
        .open(&file)?
        .set_len(MAX_WAV + 1)?;
    assert!(read_wav(&file).is_none());
    fs::write(&file, b"RIFF....junk")?;
    assert!(read_wav(&file).is_none());
    Ok(())
}
