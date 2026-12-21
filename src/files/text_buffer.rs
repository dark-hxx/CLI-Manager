use super::*;
use std::{io::Write, time::SystemTime};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub raw: String,
    modified: SystemTime,
    identity: (u64, u64),
    linked: bool,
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

impl Snapshot {
    pub(super) fn read(path: &Path) -> Result<Self, Issue> {
        let file = open_read(path, false)?;
        let meta = file.metadata()?;
        if !meta.is_file() || is_link(&meta) {
            return Err(Issue::Unsupported);
        }
        if meta.len() > MAX_BYTES as u64 {
            return Err(Issue::Large);
        }
        let (identity, linked) = identity(&file)?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BYTES {
            return Err(Issue::Large);
        }
        Ok(Self {
            raw: String::from_utf8(bytes).map_err(|_| Issue::Unsupported)?,
            modified: meta.modified()?,
            identity,
            linked,
        })
    }

    pub(super) fn save(&self, root: &Path, relative: &Path, text: &str) -> Result<Self, Issue> {
        let root = operations::checked_root(root)?;
        let parent = relative.parent().ok_or(Issue::Outside)?;
        #[cfg(windows)]
        let _guard = operations::pin_parents(&root, parent)?;
        let path = resolve(&root, relative)?;
        let folder = resolve(&root, parent)?;
        if path.parent() != Some(folder.as_path()) || self.linked {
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
        if Self::read(&path)? != *self {
            return Err(Issue::Changed);
        }
        validate(text)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&folder).map_err(|_| Issue::WriteFailed)?;
        tmp.write_all(text.as_bytes())
            .and_then(|_| tmp.as_file().set_permissions(permissions))
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|_| Issue::WriteFailed)?;
        // Repeat after staging: the user may have edited or replaced the source while we were writing.
        if resolve(&root, relative)? != path || Self::read(&path)? != *self {
            return Err(Issue::Changed);
        }
        // Windows may reject MoveFileExW while the destination is still open, even
        // with FILE_SHARE_DELETE. Keep the parent pinned, release only the file.
        #[cfg(windows)]
        drop(writer_guard);
        // An atomic replacement changes file identity. Never adopt unrelated external edits
        // as the baseline for the next save.
        let (expected, _) = identity(tmp.as_file())?;
        tmp.persist(&path).map_err(|_| Issue::WriteFailed)?;
        let saved = Self::read(&path)?;
        if saved.identity != expected || saved.raw != text {
            return Err(Issue::Changed);
        }
        Ok(saved)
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
    pub(super) revision: u64,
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
            modified: SystemTime::UNIX_EPOCH,
            identity: (0, 0),
            linked: true,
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
            if next.len() > MAX_BYTES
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
            modified: SystemTime::UNIX_EPOCH,
            identity: (0, 1),
            linked: false,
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
