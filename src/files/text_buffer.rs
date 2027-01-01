use super::*;
use std::{borrow::Cow, io::Write, time::SystemTime};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub raw: String,
    pub(super) codec: &'static encoding_rs::Encoding,
    pub(super) stamp: FileStamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FileStamp {
    len: u64,
    modified: SystemTime,
    identity: (u64, u64),
    linked: bool,
    /// 远程文件没有本机标识，以对方给出的内容摘要判断是否变化。
    pub(super) digest: Option<[u8; 32]>,
}

#[cfg(windows)]
pub(crate) fn identity(file: &fs::File) -> io::Result<((u64, u64), bool)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the file owns the handle and the output buffer lives for the entire call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        (
            info.dwVolumeSerialNumber as u64,
            (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        ),
        info.nNumberOfLinks > 1,
    ))
}

#[cfg(unix)]
pub(crate) fn identity(file: &fs::File) -> io::Result<((u64, u64), bool)> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    Ok(((m.dev(), m.ino()), m.nlink() > 1))
}

#[cfg(not(target_os = "macos"))]
pub(super) fn open_read(path: &Path, _exclusive: bool) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        if _exclusive {
            options.share_mode(FILE_SHARE_READ);
        }
    }
    options.open(path)
}

#[cfg(target_os = "macos")]
pub(super) fn open_read(path: &Path, _exclusive: bool) -> io::Result<fs::File> {
    crate::platform::files::open_read(path)
}

impl FileStamp {
    pub(super) fn remote(digest: [u8; 32]) -> Self {
        Self {
            len: 0,
            modified: SystemTime::UNIX_EPOCH,
            identity: (0, 0),
            linked: false,
            digest: Some(digest),
        }
    }

    pub(super) fn inspect(file: &fs::File) -> Result<Self, Issue> {
        let meta = file.metadata()?;
        if !meta.is_file() || is_link(&meta) {
            return Err(Issue::Unsupported);
        }
        let (identity, linked) = identity(file)?;
        Ok(Self {
            modified: meta.modified()?,
            len: meta.len(),
            identity,
            linked,
            digest: None,
        })
    }

    fn read(path: &Path) -> Result<(Self, Vec<u8>), Issue> {
        let file = open_read(path, false)?;
        let stamp = Self::inspect(&file)?;
        if stamp.len > MAX_BYTES as u64 {
            return Err(Issue::Large);
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BYTES {
            return Err(Issue::Large);
        }
        Ok((stamp, bytes))
    }

    fn check(&self, path: &Path, original: &[u8]) -> Result<(), Issue> {
        let (stamp, bytes) = Self::read(path)?;
        if stamp != *self || bytes != original {
            return Err(Issue::Changed);
        }
        Ok(())
    }
}

impl Snapshot {
    pub(super) fn read(path: &Path) -> Result<Self, Issue> {
        let (stamp, bytes) = FileStamp::read(path)?;
        Self::decode(stamp, bytes)
    }

    pub(super) fn decode(stamp: FileStamp, bytes: Vec<u8>) -> Result<Self, Issue> {
        let (raw, codec) = encoding::decode(bytes)?;
        Ok(Self { raw, codec, stamp })
    }

    /// 按原编码得到要写入的字节，内容不合限制或丢了 BOM 时拒绝。
    pub(super) fn encoded<'a>(&self, text: &'a str) -> Result<Cow<'a, [u8]>, Issue> {
        validate(text)?;
        if self.raw.starts_with('\u{feff}') != text.starts_with('\u{feff}') {
            return Err(Issue::Encoding);
        }
        let encoded = encoding::encode(self.codec, text)?;
        if encoded.len() > MAX_BYTES {
            return Err(Issue::Large);
        }
        Ok(encoded)
    }

    pub(super) fn save(&self, root: &Path, relative: &Path, text: &str) -> Result<Self, Issue> {
        if let Some(place) = Place::parse(root) {
            return remote::save(self, &place, relative, text);
        }
        let root = operations::checked_root(root)?;
        let parent = relative.parent().ok_or(Issue::Outside)?;
        #[cfg(windows)]
        let _guard = operations::pin_parents(&root, parent)?;
        let path = resolve(&root, relative)?;
        let folder = resolve(&root, parent)?;
        if path.parent() != Some(folder.as_path()) || self.stamp.linked {
            return Err(Issue::Outside);
        }
        #[cfg(windows)]
        let writer_guard = {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
            };
            // Keep in-place writers out during staging and the final identity check.
            fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)
                .map_err(|_| Issue::WriteFailed)?
        };
        let permissions = path.symlink_metadata()?.permissions();
        if permissions.readonly() {
            return Err(Issue::WriteFailed);
        }
        let original = encoding::encode(self.codec, &self.raw)?;
        self.stamp.check(&path, &original)?;
        let encoded = self.encoded(text)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&folder).map_err(|_| Issue::WriteFailed)?;
        tmp.write_all(&encoded)
            .and_then(|_| tmp.as_file().set_permissions(permissions))
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|_| Issue::WriteFailed)?;
        // Repeat after staging: the user may have edited or replaced the source while we were writing.
        if resolve(&root, relative)? != path {
            return Err(Issue::Changed);
        }
        self.stamp.check(&path, &original)?;
        // Windows may reject MoveFileExW while the destination is still open, even
        // with FILE_SHARE_DELETE. Keep the parent pinned, release only the file.
        #[cfg(windows)]
        drop(writer_guard);
        // An atomic replacement changes file identity. Never adopt unrelated external edits
        // as the baseline for the next save.
        let (expected, _) = identity(tmp.as_file())?;
        tmp.persist(&path).map_err(|_| Issue::WriteFailed)?;
        // Do not re-detect: editing a legacy document down to ASCII must not
        // silently change the encoding of the next save in this tab.
        let (stamp, bytes) = FileStamp::read(&path)?;
        if stamp.identity != expected || bytes != encoded.as_ref() {
            return Err(Issue::Changed);
        }
        Ok(Self {
            raw: text.to_owned(),
            codec: self.codec,
            stamp,
        })
    }
}

pub(super) fn validate(text: &str) -> Result<(), Issue> {
    if text.len() > MAX_BYTES {
        return Err(Issue::Large);
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err(Issue::Unsupported);
    }
    for (index, line) in text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .enumerate()
    {
        if index >= MAX_LINES {
            return Err(Issue::Large);
        }
        if line.len() > MAX_LINE_BYTES {
            return Err(Issue::LongLine);
        }
    }
    Ok(())
}

struct Change {
    start: usize,
    removed: String,
    inserted: String,
}

pub(crate) struct Buffer {
    pub(super) original: Snapshot,
    pub(crate) memory: bool,
    pub(crate) notes: bool,
    pub text: String,
    pub lines: Vec<Range<usize>>,
    pub caret: usize,
    pub anchor: usize,
    pub newline: &'static str,
    pub widest: usize,
    pub(crate) revision: u64,
    undo: Vec<Change>,
    redo: Vec<Change>,
}

pub(crate) fn columns(s: &str) -> usize {
    s.chars()
        .map(|c| {
            if c == '\t' {
                4
            } else if c.is_ascii() {
                1
            } else {
                2
            }
        })
        .sum()
}

impl Buffer {
    pub(crate) fn document(raw: &str) -> Self {
        let mut b = Self::new(Snapshot {
            raw: raw.replace("\r\n", "\n").replace('\r', "\n"),
            codec: encoding_rs::UTF_8,
            stamp: FileStamp {
                len: 0,
                modified: SystemTime::UNIX_EPOCH,
                identity: (0, 0),
                linked: true,
                digest: None,
            },
        });
        b.newline = "\n";
        b.memory = true;
        b
    }
    pub(super) fn new(original: Snapshot) -> Self {
        let text = original.raw.clone();
        let start = text.len() - text.strip_prefix('\u{feff}').unwrap_or(&text).len();
        let newline = match text.find(['\r', '\n']) {
            Some(i) if text[i..].starts_with("\r\n") => "\r\n",
            Some(i) if text[i..].starts_with('\r') => "\r",
            Some(_) => "\n",
            None if cfg!(windows) => "\r\n",
            None => "\n",
        };
        let mut this = Self {
            original,
            memory: false,
            notes: false,
            text,
            caret: start,
            anchor: start,
            newline,
            lines: vec![],
            undo: vec![],
            redo: vec![],
            widest: 0,
            revision: 0,
        };
        this.index();
        this
    }

    pub(crate) fn mark_saved(&mut self) {
        self.original.raw.clone_from(&self.text);
    }
    pub fn dirty(&self) -> bool {
        self.original.raw != self.text
    }

    pub(super) fn has_history(&self) -> bool {
        !self.undo.is_empty() || !self.redo.is_empty()
    }

    pub(super) fn model_bytes(&self) -> usize {
        self.text.capacity()
            + self.lines.capacity() * size_of::<Range<usize>>()
            + self
                .undo
                .iter()
                .chain(&self.redo)
                .map(|edit| edit.removed.capacity() + edit.inserted.capacity())
                .sum::<usize>()
    }

    fn index(&mut self) {
        self.revision += 1;
        self.lines.clear();
        let mut start = if self.original.raw.starts_with('\u{feff}') {
            3
        } else {
            0
        };
        let mut max = 0;
        self.widest = 0;
        loop {
            let end = self.text[start..]
                .find(['\r', '\n'])
                .map_or(self.text.len(), |i| start + i);
            let width = columns(&self.text[start..end]);
            if width > max {
                max = width;
                self.widest = self.lines.len();
            }
            self.lines.push(start..end);
            if end == self.text.len() {
                break;
            }
            start = end
                + if self.text[end..].starts_with("\r\n") {
                    2
                } else {
                    1
                };
        }
    }

    pub fn row(&self) -> usize {
        self.lines
            .partition_point(|r| r.start <= self.caret)
            .saturating_sub(1)
    }
    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }
    pub fn select_all(&mut self) {
        self.anchor = self.lines[0].start;
        self.caret = self.text.len();
    }
    pub fn jump(&mut self, at: usize, extend: bool) {
        // Joining two lines can bring a lone CR next to LF. Never leave the
        // cursor between the two bytes of a CRLF pair.
        self.caret = if at > 0 && self.text.as_bytes().get(at - 1..=at) == Some(b"\r\n") {
            at + 1
        } else {
            at
        };
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn navigate(&mut self, key: &str, extend: bool, ctrl: bool) {
        let row = self.row();
        let line = &self.lines[row];
        let target = match key {
            "left" | "right" if !extend && self.anchor != self.caret => {
                let range = self.selection();
                if key == "left" {
                    range.start
                } else {
                    range.end
                }
            }
            "home" if ctrl => self.lines[0].start,
            "end" if ctrl => self.text.len(),
            "home" => line.start,
            "end" => line.end,
            "left" if self.caret == line.start => {
                self.lines[row.saturating_sub(1)].end.min(self.caret)
            }
            "right" if self.caret == line.end => {
                self.lines.get(row + 1).map_or(self.text.len(), |r| r.start)
            }
            "left" => self.text[..self.caret]
                .char_indices()
                .next_back()
                .map_or(line.start, |(at, _)| at),
            "right" => {
                self.caret
                    + self.text[self.caret..]
                        .chars()
                        .next()
                        .map_or(0, char::len_utf8)
            }
            "up" | "down" | "pageup" | "pagedown" => {
                let step = if key.starts_with("page") { 12 } else { 1 };
                let target = if key.ends_with("up") {
                    row.saturating_sub(step)
                } else {
                    (row + step).min(self.lines.len() - 1)
                };
                let column = self.text[line.start..self.caret].chars().count();
                let other = &self.lines[target];
                self.text[other.clone()]
                    .char_indices()
                    .nth(column)
                    .map_or(other.end, |(i, _)| other.start + i)
            }
            _ => return,
        };
        self.jump(target, extend);
    }

    pub fn edit(&mut self, value: &str) -> Result<(), Issue> {
        if value.len() > MAX_BYTES {
            return Err(Issue::Large);
        }
        let inserted = value
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\n', self.newline);
        self.replace_exact(self.selection(), inserted)
    }

    // Batch edits must not normalize untouched mixed line endings.
    pub(super) fn replace_exact(
        &mut self,
        range: Range<usize>,
        inserted: String,
    ) -> Result<(), Issue> {
        if self.text.len() - range.len() + inserted.len() > MAX_BYTES {
            return Err(Issue::Large);
        }
        let removed = self.text[range.clone()].to_owned();
        if removed == inserted {
            self.jump(range.end, false);
            return Ok(());
        }
        let mut next = self.text.clone();
        next.replace_range(range.clone(), &inserted);
        if self.memory {
            // Provider configuration documents have a separate 512 KiB limit.
            if next.len() > 512 * 1024
                || next
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\t' | '\n'))
            {
                return Err(Issue::Unsupported);
            }
        } else {
            validate(&next)?;
        }
        self.text = next;
        self.index();
        self.jump(range.start + inserted.len(), false);
        self.undo.push(Change {
            start: range.start,
            removed,
            inserted,
        });
        self.redo.clear();
        let mut size = 0;
        let keep = self
            .undo
            .iter()
            .rev()
            .take(256)
            .take_while(|change| {
                size += change.removed.len() + change.inserted.len();
                size <= 2 * 1024 * 1024
            })
            .count();
        self.undo.drain(..self.undo.len() - keep);
        Ok(())
    }

    pub fn history(&mut self, redo: bool) {
        let Some(change) = (if redo {
            self.redo.pop()
        } else {
            self.undo.pop()
        }) else {
            return;
        };
        let (before, after) = if redo {
            (&change.removed, &change.inserted)
        } else {
            (&change.inserted, &change.removed)
        };
        self.text
            .replace_range(change.start..change.start + before.len(), after);
        self.index();
        self.jump(change.start + after.len(), false);
        if redo {
            self.undo.push(change);
        } else {
            self.redo.push(change);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(text: &str) -> Buffer {
        Buffer::new(Snapshot {
            raw: text.into(),
            codec: encoding_rs::UTF_8,
            stamp: FileStamp {
                len: 0,
                modified: SystemTime::UNIX_EPOCH,
                identity: (0, 1),
                linked: false,
                digest: None,
            },
        })
    }

    #[test]
    fn crlf_boundaries_unicode_and_multiline_history() {
        let mut b = sample("\u{feff}甲😀\r\n\t乙\r\n");
        assert_eq!(b.lines.len(), 3);
        assert_eq!(b.caret, 3);
        b.navigate("end", false, false);
        b.navigate("right", true, false);
        assert_eq!(&b.text[b.selection()], "\r\n");
        b.edit("").unwrap();
        assert_eq!(b.text, "\u{feff}甲😀\t乙\r\n");
        b.history(false);
        assert!(!b.dirty());
        b.history(true);
        b.select_all();
        b.edit("a\nb\r\nc\r").unwrap();
        assert_eq!(b.text, "\u{feff}a\r\nb\r\nc\r\n");
        b.history(false);
        assert_eq!(b.text, "\u{feff}甲😀\t乙\r\n");
        b.navigate("home", false, true);
        b.navigate("right", false, false);
        b.navigate("right", true, false);
        assert_eq!(&b.text[b.selection()], "😀");
        b.edit("好").unwrap();
        assert_eq!(b.text, "\u{feff}甲好\t乙\r\n");
    }

    #[test]
    fn preserve_bom_tabs_and_mixed_line_endings_across_atomic_save() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let relative = Path::new("draft.txt");
        let path = root.join(relative);
        fs::write(&path, "\u{feff}abc\t\r\n下一行\nlast\r").unwrap();
        let mut b = Buffer::new(read_text(root, relative).unwrap());
        b.navigate("end", false, false);
        b.edit("xyz\n123").unwrap();
        b.original.save(root, relative, &b.text).unwrap();
        let saved = read_text(root, relative).unwrap();
        assert_eq!(saved.raw, "\u{feff}abc\txyz\r\n123\r\n下一行\nlast\r");
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
        assert_eq!(
            b.original.save(root, relative, "overwrite"),
            Err(Issue::Changed)
        );
    }

    #[test]
    fn utf16_both_orders_preserve_bom_surrogates_and_mixed_endings() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let name = Path::new("utf16.txt");
        for (codec, order) in [
            (
                encoding_rs::UTF_16LE,
                u16::to_le_bytes as fn(u16) -> [u8; 2],
            ),
            (encoding_rs::UTF_16BE, u16::to_be_bytes),
        ] {
            let bytes = |s: &str| s.encode_utf16().flat_map(order).collect::<Vec<_>>();
            fs::write(root.join(name), bytes("\u{feff}一\r\n🙂\n")).unwrap();
            let mut b = Buffer::new(read_text(root, name).unwrap());
            assert_eq!(b.original.codec, codec);
            assert_eq!(b.caret, 3);
            b.edit("二").unwrap();
            b.original = b.original.save(root, name, &b.text).unwrap();
            assert_eq!(
                fs::read(root.join(name)).unwrap(),
                bytes("\u{feff}二一\r\n🙂\n")
            );
            assert_eq!(b.original, read_text(root, name).unwrap());
        }
    }

    #[test]
    fn file_and_provider_size_limits_are_independent() {
        let dir = tempfile::tempdir().unwrap();
        let path = Path::new("large.md");
        let text = format!("{}\n", "a".repeat(1023)).repeat(1024);
        fs::write(dir.path().join(path), &text).unwrap();
        let snapshot = read_text(dir.path(), path).unwrap();
        assert_eq!(snapshot.raw, text);
        assert!(Buffer::document("").edit(&text).is_err());
        let mut buffer = Buffer::new(snapshot);
        assert_eq!(buffer.edit("x"), Err(Issue::Large));
        assert!(!buffer.dirty());
    }

    #[test]
    fn gbk_survives_ascii_save_and_unmappable_characters_do_not_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let name = Path::new("legacy.txt");
        let original = "你好，世界。这是一个中文编码测试。";
        fs::write(root.join(name), encoding_rs::GBK.encode(original).0).unwrap();
        let mut b = Buffer::new(read_text(root, name).unwrap());
        assert_eq!(b.original.codec, encoding_rs::GBK);
        assert_eq!(b.text, original);
        b.select_all();
        b.edit("ascii").unwrap();
        b.original = b.original.save(root, name, &b.text).unwrap();
        b.edit("🙂").unwrap();
        assert_eq!(b.original.save(root, name, &b.text), Err(Issue::Encoding));
        assert!(b.dirty());
        assert_eq!(fs::read(root.join(name)).unwrap(), b"ascii");
        b.history(false);
        b.edit("中文").unwrap();
        b.original.save(root, name, &b.text).unwrap();
        assert_eq!(
            fs::read(root.join(name)).unwrap(),
            encoding_rs::GBK.encode("ascii中文").0.as_ref()
        );
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    fn changed_byte_order_is_a_conflict_even_when_text_and_timestamp_match() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let name = Path::new("冲突.txt");
        let path = root.join(name);
        fs::write(&path, [0xff, 0xfe, b'a', 0]).unwrap();
        let original = read_text(root, name).unwrap();
        let external = [0xfe, 0xff, 0, b'a'];
        fs::write(&path, external).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(original.stamp.modified)
            .unwrap();
        let other = read_text(root, name).unwrap();
        assert_eq!(original.stamp, other.stamp);
        assert_eq!(original.raw, other.raw);
        assert_eq!(original.save(root, name, "\u{feff}b"), Err(Issue::Changed));
        assert_eq!(fs::read(&path).unwrap(), external);
    }

    #[test]
    fn malformed_bom_data_never_falls_back_to_legacy_encodings() {
        for bytes in [
            vec![0xff, 0xfe, 0],
            vec![0xfe, 0xff, 0xd8, 0],
            vec![0xef, 0xbb, 0xbf, 0xff],
        ] {
            assert_eq!(encoding::decode(bytes), Err(Issue::Unsupported));
        }
    }

    #[test]
    fn successive_atomic_saves_keep_undo_and_reject_external_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = Path::new("编辑.txt");
        fs::write(root.join(path), "a").unwrap();
        let mut b = Buffer::new(read_text(root, path).unwrap());
        b.navigate("end", false, false);
        for addition in ["1", "2"] {
            b.edit(addition).unwrap();
            b.original = b.original.save(root, path, &b.text).unwrap();
            assert!(!b.dirty());
        }
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), "a12");
        b.history(false);
        assert!(b.dirty());
        fs::write(root.join(path), "outside").unwrap();
        assert_eq!(b.original.save(root, path, &b.text), Err(Issue::Changed));
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), "outside");
    }

    #[test]
    fn refuse_changed_sources_links_metadata_and_too_large_input() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = Path::new("demo.txt");
        let target = root.join(path);
        fs::write(&target, "source").unwrap();
        let mut b = Buffer::new(read_text(root, path).unwrap());
        b.select_all();
        for invalid in [
            "\0".into(),
            "x".repeat(MAX_LINE_BYTES + 1),
            "\n".repeat(MAX_LINES + 1),
        ] {
            assert!(b.edit(&invalid).is_err());
            assert_eq!(b.text, "source");
        }
        fs::write(&target, "remote").unwrap();
        assert_eq!(b.original.save(root, path, "mine"), Err(Issue::Changed));
        assert_eq!(fs::read_to_string(&target).unwrap(), "remote");
        fs::hard_link(&target, root.join("alias")).unwrap();
        let source = Snapshot::read(&target).unwrap();
        assert_eq!(source.save(root, path, "mine"), Err(Issue::Outside));
        assert_eq!(
            source.save(root, Path::new(".git"), "mine"),
            Err(Issue::Outside)
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "remote");
    }

    #[test]
    fn empty_file_and_lf_without_trailing_newline() {
        let mut b = sample("");
        assert_eq!(b.lines.len(), 1);
        b.edit("test").unwrap();
        assert_eq!(b.text, "test");
        let mut lf = sample("one\ntwo");
        lf.navigate("end", false, true);
        lf.edit("\r\n三").unwrap();
        assert_eq!(lf.text, "one\ntwo\n三");
        lf.navigate("home", false, true);
        lf.navigate("down", false, false);
        assert_eq!(lf.row(), 1);
    }
}
