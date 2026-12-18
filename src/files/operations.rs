//! Project-relative operations. Mutations are single-entry only and never replace an existing name.
use super::{Entry, Issue, Listing, MAX_ROWS, is_link, list_folder, resolve};
#[cfg(target_os = "macos")]
pub(super) use crate::platform::files::{create_dir, create_file, rename_exclusive};
#[cfg(any(test, not(target_os = "macos")))]
use std::fs;
#[cfg(not(target_os = "macos"))]
pub(super) use std::fs::create_dir;
use std::{
    collections::VecDeque,
    ffi::OsStr,
    io,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[cfg(not(target_os = "macos"))]
pub(super) fn create_file(path: &Path) -> io::Result<fs::File> {
    fs::File::create_new(path)
}

#[derive(Clone)]
pub(super) enum Action {
    Search,
    File(PathBuf),
    Folder(PathBuf),
    Rename(PathBuf),
}

pub(crate) fn allowed_name(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    valid_component(name, cfg!(target_os = "macos"))
}

fn valid_component(name: &str, mac: bool) -> bool {
    // Backslashes also delimit components in copied AI paths.
    if name.is_empty()
        || matches!(name, "." | "..")
        || name.encode_utf16().count() > 255
        || name.chars().any(|c| c.is_control() || "/\\".contains(c))
        || name.eq_ignore_ascii_case(".git")
    {
        return false;
    }
    if mac {
        // HFS+ may ignore these characters when comparing names. Never
        // admit an alias of .git even on a case-insensitive volume.
        return !name
            .chars()
            .filter(|c| !matches!(*c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}'))
            .map(|c| c.to_ascii_lowercase())
            .eq(".git".chars());
    }
    if name.ends_with(['.', ' ']) || name.contains(['<', '>', ':', '"', '|', '?', '*']) {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return false;
    }
    if let Some(n) = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        && matches!(
            n,
            "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        )
    {
        return false;
    }
    // A DOS short alias of .git must not become a second entrance to repo metadata.
    !stem
        .strip_prefix("GIT~")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn checked_root(root: &Path) -> Result<PathBuf, Issue> {
    if !root.is_absolute() || is_link(&root.symlink_metadata()?) {
        return Err(Issue::Outside);
    }
    // Canonicalizing first would silently accept a swapped ancestor of the project.
    #[cfg(target_os = "macos")]
    let _root = crate::platform::files::open_read(root).map_err(|_| Issue::Outside)?;
    let canonical = root.canonicalize()?;
    for component in root.components().chain(canonical.components()) {
        if matches!(component, Component::ParentDir)
            || matches!(component,Component::Normal(name) if !allowed_name(name))
        {
            return Err(Issue::Outside);
        }
    }
    Ok(canonical)
}

pub(super) fn write_error(err: io::Error) -> Issue {
    if err.kind() == io::ErrorKind::AlreadyExists {
        Issue::Conflict
    } else {
        Issue::WriteFailed
    }
}

// Keep directory handles open without FILE_SHARE_DELETE during the final check and write.
// This also rejects junctions swapped in after enumeration.
#[cfg(windows)]
pub(crate) fn pin_parents(root: &Path, parent: &Path) -> Result<Vec<fs::File>, Issue> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let mut handles = Vec::new();
    let mut path = root.to_owned();
    for component in std::iter::once(None).chain(parent.components().map(Some)) {
        if let Some(component) = component {
            let Component::Normal(name) = component else {
                return Err(Issue::Outside);
            };
            if !allowed_name(name) {
                return Err(Issue::Outside);
            }
            path.push(name);
        }
        let handle = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)?;
        let meta = handle.metadata()?;
        if is_link(&meta) || !meta.is_dir() {
            return Err(Issue::Outside);
        }
        handles.push(handle);
    }
    Ok(handles)
}

#[cfg(windows)]
pub(super) fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both buffers are NUL terminated and live until the synchronous call returns.
    // Unlike std::fs::rename, MoveFileW never replaces the destination.
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::{
        ffi::{CString, c_char, c_int, c_uint},
        os::unix::ffi::OsStrExt,
    };
    unsafe extern "C" {
        fn renameat2(
            a: c_int,
            old: *const c_char,
            b: c_int,
            new: *const c_char,
            flags: c_uint,
        ) -> c_int;
    }
    let old = CString::new(from.as_os_str().as_bytes())?;
    let new = CString::new(to.as_os_str().as_bytes())?;
    const AT_FDCWD: c_int = -100;
    const RENAME_NOREPLACE: c_uint = 1;
    // SAFETY: both pointers reference owned NUL-terminated strings throughout the call.
    if unsafe {
        renameat2(
            AT_FDCWD,
            old.as_ptr(),
            AT_FDCWD,
            new.as_ptr(),
            RENAME_NOREPLACE,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(super) fn rename_exclusive(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(super) fn change(root: &Path, action: &Action, name: &str) -> Result<PathBuf, Issue> {
    if !allowed_name(OsStr::new(name)) {
        return Err(Issue::InvalidName);
    }
    let parent = match action {
        Action::File(p) | Action::Folder(p) => p.as_path(),
        Action::Rename(source) => source.parent().ok_or(Issue::Outside)?,
        Action::Search => return Err(Issue::Outside),
    };
    let root = checked_root(root)?;
    #[cfg(windows)]
    let _handles = pin_parents(&root, parent)?;
    let directory = resolve(&root, parent)?;
    if !directory.is_dir() {
        return Err(Issue::Outside);
    }
    let target = directory.join(name);
    match target.symlink_metadata() {
        Ok(_) => return Err(Issue::Conflict),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(write_error(e)),
    }
    match action {
        Action::File(_) => {
            create_file(&target).map_err(write_error)?;
        }
        Action::Folder(_) => create_dir(&target).map_err(write_error)?,
        Action::Rename(relative) => {
            let source = resolve(&root, relative)?;
            let meta = source.symlink_metadata()?;
            if source.parent() != Some(directory.as_path())
                || is_link(&meta)
                || !(meta.is_file() || meta.is_dir())
            {
                return Err(Issue::Outside);
            }
            rename_exclusive(&source, &target).map_err(write_error)?;
        }
        Action::Search => return Err(Issue::Outside),
    }
    Ok(parent.join(name))
}

// Walk breadth first so a large vendored subtree does not hide all top-level matches.
// Only names are indexed, never file contents, and only while the search is open.
pub(super) fn search_index(root: &Path, cancel: &AtomicBool) -> Result<Listing, Issue> {
    let mut queue = VecDeque::from([PathBuf::new()]);
    let mut rows = Vec::new();
    let mut limited = false;
    while let Some(folder) = queue.pop_front() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Issue::Unavailable);
        }
        let listing = match list_folder(root, &folder) {
            Ok(listing) => listing,
            Err(e) if folder.as_os_str().is_empty() => return Err(e),
            Err(_) => {
                limited = true;
                continue;
            }
        };
        limited |= listing.limited;
        for entry in listing.entries {
            if rows.len() == MAX_ROWS {
                return Ok(Listing {
                    entries: rows,
                    limited: true,
                });
            }
            if entry.folder {
                queue.push_back(entry.relative.clone());
            }
            rows.push(entry);
        }
    }
    Ok(Listing {
        entries: rows,
        limited,
    })
}

pub(super) fn reveal(root: &Path, target: &Path) -> Result<Listing, Issue> {
    let mut listing = list_folder(root, Path::new(""))?;
    let mut parent = PathBuf::new();
    let ancestors = target.parent().ok_or(Issue::Outside)?;
    for part in ancestors.components() {
        let Component::Normal(name) = part else {
            return Err(Issue::Outside);
        };
        parent.push(name);
        let index = listing
            .entries
            .iter()
            .position(|entry| entry.relative == parent && entry.folder)
            .ok_or(Issue::Unavailable)?;
        let nested = list_folder(root, &parent)?;
        if listing.entries.len() + nested.entries.len() > MAX_ROWS {
            return Err(Issue::TooMany);
        }
        listing.limited |= nested.limited;
        listing.entries[index].expanded = true;
        listing.entries.splice(index + 1..index + 1, nested.entries);
    }
    Ok(listing)
}

pub(super) fn matches(entry: &Entry, query: &str) -> bool {
    query.is_empty()
        || entry
            .relative
            .to_string_lossy()
            .replace('\\', "/")
            .to_lowercase()
            .contains(query)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn project_ancestor_link_cannot_redirect_an_edit() -> io::Result<()> {
        let home = tempfile::tempdir_in("/tmp")?;
        let real = home.path().join("real");
        fs::create_dir_all(real.join("project"))?;
        let alias = home.path().join("alias");
        std::os::unix::fs::symlink(&real, &alias)?;
        let action = Action::File(PathBuf::new());
        assert_eq!(
            change(&alias.join("project"), &action, "other"),
            Err(Issue::Outside)
        );
        assert!(!real.join("project/other").exists());
        change(&real.join("project"), &action, "ok").unwrap();
        Ok(())
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn create_rename_and_reveal_use_the_same_parent_and_preserve_contents() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let parent = change(root, &Action::Folder(PathBuf::new()), "源代码").unwrap();
        let file = change(root, &Action::File(parent.clone()), "first.txt").unwrap();
        fs::write(root.join(&file), "protected data").unwrap();
        assert_eq!(
            change(root, &Action::File(parent.clone()), "first.txt"),
            Err(Issue::Conflict)
        );
        let duplicate = change(root, &Action::File(parent.clone()), "second.txt").unwrap();
        assert!(rename_exclusive(&root.join(&file), &root.join(&duplicate)).is_err());
        assert_eq!(
            change(root, &Action::Rename(file.clone()), "second.txt"),
            Err(Issue::Conflict)
        );
        assert_eq!(fs::read(root.join(&duplicate)).unwrap(), b"");
        let renamed = change(root, &Action::Rename(file.clone()), "说明.txt").unwrap();
        assert_eq!(renamed, parent.join("说明.txt"));
        assert!(!root.join(file).exists());
        assert_eq!(fs::read(root.join(&renamed)).unwrap(), b"protected data");
        let new_dir = change(root, &Action::Rename(parent), "src").unwrap();
        let result = reveal(root, &new_dir.join("说明.txt")).unwrap();
        assert!(
            result
                .entries
                .iter()
                .any(|e| e.expanded && e.relative == new_dir)
        );
        assert!(
            result
                .entries
                .iter()
                .any(|e| e.relative == new_dir.join("说明.txt"))
        );
    }

    #[test]
    fn rejects_path_injection_reserved_names_and_git_aliases() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for name in [
            "",
            ".",
            "..",
            "../file",
            "a/b",
            r"a\b",
            r"C:\other",
            "a\tb",
            ".GIT",
        ] {
            assert_eq!(
                change(root, &Action::File(PathBuf::new()), name),
                Err(Issue::InvalidName),
                "{name}"
            );
        }
        for name in [
            "document:stream",
            "test?",
            "a*b",
            "trailing ",
            "x.",
            "aux",
            "CON.txt",
            "com1.test",
            "LPT¹",
            "conin$",
            "PRN .txt",
            "GIT~1",
        ] {
            assert!(!valid_component(name, false), "{name}");
            assert!(valid_component(name, true), "{name}");
        }
        assert!(!valid_component(".G\u{200c}IT", true));
        assert!(!valid_component(".git\u{feff}", true));
        assert!(valid_component("aux:构建报告?.md", true));
        assert!(!allowed_name(OsStr::new(&"x".repeat(256))));
        assert!(allowed_name(OsStr::new(".gitignore")));
        assert!(allowed_name(OsStr::new("COMPILE.rs")));
        fs::create_dir(root.join(".git")).unwrap();
        for parent in [PathBuf::from(".git"), PathBuf::from(".."), root.to_owned()] {
            assert!(change(root, &Action::File(parent), "test.txt").is_err());
        }
        assert!(change(root, &Action::Rename(".git".into()), "untouched").is_err());
        assert!(change(root, &Action::Rename(PathBuf::new()), "outside").is_err());
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    fn search_uses_paths_not_contents_and_skips_metadata_and_cancelled_jobs() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("Src")).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(".git/hidden"), "data").unwrap();
        fs::write(root.join("Src/README.md"), "needle").unwrap();
        let listing = search_index(root, &AtomicBool::new(false)).unwrap();
        assert_eq!(listing.entries.len(), 2);
        assert!(
            listing
                .entries
                .iter()
                .any(|entry| matches(entry, "src/readme"))
        );
        assert!(!listing.entries.iter().any(|entry| matches(entry, "needle")));
        assert!(search_index(root, &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn mutation_refuses_link_parent_and_link_rename() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let other = temp.path().join("other");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&other).unwrap();
        #[cfg(windows)]
        if let Err(err) = std::os::windows::fs::symlink_dir(&other, root.join("link")) {
            if err.raw_os_error() == Some(1314) {
                return;
            }
            panic!("link creation failed: {err}");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&other, root.join("link")).unwrap();
        assert!(change(&root, &Action::File("link".into()), "escape").is_err());
        assert!(change(&root, &Action::Rename("link".into()), "new").is_err());
        assert!(!other.join("escape").exists());
    }
}
