//! Finder publishes one file URL per pasteboard item. A move in Finder is
//! chosen at paste time, so a cut initiated here stays local to the app.
use objc2::{rc::autoreleasepool, runtime::ProtocolObject};
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSURL};
use std::path::PathBuf;

pub(crate) fn revision() -> Option<u64> {
    NSPasteboard::generalPasteboard()
        .changeCount()
        .try_into()
        .ok()
}

pub(crate) fn publish(paths: &[PathBuf], cut: bool) -> Result<u64, ()> {
    if cut || paths.is_empty() || paths.len() > 4096 {
        return Err(());
    }
    autoreleasepool(|_| {
        let mut urls = Vec::with_capacity(paths.len());
        for path in paths {
            if !path.is_absolute() || path.file_name().is_none() {
                return Err(());
            }
            let url = NSURL::from_file_path(path).ok_or(())?;
            urls.push(ProtocolObject::<dyn NSPasteboardWriting>::from_retained(
                url,
            ));
        }
        let items = NSArray::from_retained_slice(&urls);
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        if !board.writeObjects(&items) {
            return Err(());
        }
        board.changeCount().try_into().map_err(|_| ())
    })
}

pub(crate) fn clear_cut(_: u64) {}

pub(crate) fn read_paths() -> Result<Vec<PathBuf>, ()> {
    autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        let Some(items) = board.pasteboardItems() else {
            return Ok(Vec::new());
        };
        if items.count() > 4096 {
            return Err(());
        }
        let mut paths = Vec::new();
        for i in 0..items.count() {
            let item = items.objectAtIndex(i);
            // SAFETY: immutable AppKit file URL pasteboard type constant.
            let Some(s) = item.stringForType(unsafe { NSPasteboardTypeFileURL }) else {
                continue;
            };
            let url = url::Url::parse(&s.to_string()).map_err(|_| ())?;
            if url.scheme() != "file" {
                return Err(());
            }
            let path = url.to_file_path()?;
            if !path.is_absolute() || path.file_name().is_none() {
                return Err(());
            }
            paths.push(path);
        }
        Ok(paths)
    })
}
