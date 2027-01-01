//! Per-distribution drive roots. Only refresh when already entering WSL, never
//! from link hit-testing, project rendering or once per history record.
use super::*;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

// Only genuine drive roots, not a Linux directory named /mnt/c, a network
// share, or a mount of a subdirectory. wslpath may add a trailing slash.
const PROBE: &str = r#"
while read -r src mount fs rest; do
  case "$fs" in drvfs|9p) ;; *) continue;; esac
  case "$src" in [a-zA-Z]:\\134|[a-zA-Z]:) ;; *) continue;; esac
  drive="${src%:*}"
  root=$(printf '%b' "$mount")
  if command -v wslpath >/dev/null 2>&1; then
    path=$(wslpath -u "$drive:/" 2>/dev/null) || continue
    [ "${path%/}" = "$root" ] || continue
  fi
  printf '%s\0%s\0' "$drive" "$root"
done </proc/mounts
"#;

#[derive(Clone, Debug, Default)]
struct Roots(Vec<(char, String)>);

impl Roots {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut roots = Self::default();
        if text.is_empty() {
            return Some(roots);
        }
        let mut fields = text.strip_suffix('\0')?.split('\0');
        while let Some(letter) = fields.next() {
            let root = fields.next()?;
            if letter.len() != 1
                || !letter.as_bytes()[0].is_ascii_alphabetic()
                || !valid_linux(root)
                || root.contains(['\\', ':'])
                || root.ends_with('/')
                || clean(root) != root
            {
                return None;
            }
            let drive = letter.to_ascii_uppercase().chars().next()?;
            if roots.0.iter().any(|(d, r)| *d == drive || r == root) {
                return None;
            }
            roots.0.push((drive, root.to_owned()));
        }
        roots
            .0
            .sort_by_key(|(_, root)| std::cmp::Reverse(root.len()));
        Some(roots)
    }

    fn linux(&self, path: &Path) -> Option<String> {
        let raw = path.to_str()?;
        let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw);
        let [drive, b':', b'/' | b'\\', ..] = raw.as_bytes() else {
            return None;
        };
        let (_, root) = self
            .0
            .iter()
            .find(|(letter, _)| *letter == drive.to_ascii_uppercase() as char)?;
        let tail = clean(&raw[3..]);
        let result = format!("{root}{}", tail.trim_end_matches('/'));
        (valid_linux(&result)
            && !tail.contains(':')
            && self.matched(&result)?.0 == drive.to_ascii_uppercase() as char)
            .then_some(result)
    }

    fn matched(&self, path: &str) -> Option<&(char, String)> {
        self.0.iter().find(|(_, root)| {
            path.strip_prefix(root)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
        })
    }

    fn windows(&self, path: &str) -> Option<PathBuf> {
        if !valid_linux(path) || path.contains(['\\', ':']) {
            return None;
        }
        let (letter, root) = self.matched(path)?;
        Some(PathBuf::from(format!(
            "{letter}:{}",
            clean(&path[root.len()..]).replace('/', "\\")
        )))
    }
}

static CACHE: LazyLock<Mutex<HashMap<String, (Instant, Roots)>>> = LazyLock::new(Default::default);

fn probe(name: &str) -> Option<Roots> {
    let mut cmd = command(Some(name))?;
    cmd.args(["--cd", "/", "--exec", "/bin/sh", "-c", PROBE]);
    let out = collect(cmd, b"", 64 * 1024, TIMEOUT).ok()?;
    if out.code != Some(0) {
        return None;
    }
    Roots::parse(&out.bytes)
}

pub(crate) fn refresh(name: &str) {
    #[cfg(test)]
    if FIXTURE.with(|f| f.get()) {
        return;
    }
    let key = name.to_ascii_lowercase();
    if let Ok(cache) = CACHE.lock()
        && cache
            .get(&key)
            .is_some_and(|(stamp, _)| stamp.elapsed() < Duration::from_secs(30))
    {
        return;
    }
    let roots = probe(name);
    if let Ok(mut cache) = CACHE.lock() {
        if let Some(roots) = roots {
            cache.insert(key, (Instant::now(), roots));
        } else {
            cache.remove(&key);
        }
    }
}

fn with_roots<T>(name: Option<&str>, f: impl FnOnce(&Roots) -> Option<T>) -> Option<T> {
    #[cfg(test)]
    if FIXTURE.with(|v| v.get()) {
        return f(&Roots(
            (b'A'..=b'Z')
                .map(|d| {
                    (
                        d as char,
                        format!("/mnt/{}", d.to_ascii_lowercase() as char),
                    )
                })
                .collect(),
        ));
    }
    let key = name
        .map(str::to_owned)
        .or_else(default_distro)?
        .to_ascii_lowercase();
    let cache = CACHE.lock().ok()?;
    f(&cache.get(&key)?.1)
}

pub(crate) fn linux(name: Option<&str>, path: &Path) -> Option<String> {
    with_roots(name, |roots| roots.linux(path))
}
pub(crate) fn windows(name: Option<&str>, path: &str) -> Option<PathBuf> {
    with_roots(name, |roots| roots.windows(path))
}

#[cfg(test)]
thread_local! { static FIXTURE:std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
#[cfg(test)]
pub(crate) fn fixture() {
    FIXTURE.with(|v| v.set(true));
}

#[test]
fn custom_roots_are_exact_and_do_not_invent_missing_drives() {
    let roots = Roots::parse(b"C\0/mnt/host/c\0F\0/my files/f\0").unwrap();
    assert_eq!(
        roots.linux(Path::new(r"F:\app a")).unwrap(),
        "/my files/f/app a"
    );
    assert_eq!(
        roots.windows("/mnt/host/c/demo").unwrap(),
        Path::new(r"C:\demo")
    );
    assert_eq!(roots.windows("/mnt/host/c").unwrap(), Path::new(r"C:\"));
    for path in [
        "/mnt/c/demo",
        "/mnt/host/cache",
        "/mnt/host/c/../x",
        "/mnt/host/c/a:b",
    ] {
        assert!(roots.windows(path).is_none());
    }
    assert!(roots.linux(Path::new(r"D:\demo")).is_none());
    assert!(Roots::parse(b"").unwrap().windows("/mnt/c").is_none());
    assert!(Roots::parse(b"F\0/root\0C\0/root\0").is_none());
    assert!(Roots::parse(b"F\0/../root\0").is_none());
}

#[cfg(windows)]
#[test]
#[ignore = "requires an explicitly selected distribution with C: mounted"]
fn real_mounts_round_trip() {
    let name = std::env::var("CLI_MANAGER_WSL_TEST_DISTRO").unwrap();
    let roots = probe(&name).unwrap();
    let path = Path::new(r"C:\Windows");
    let linux = roots.linux(path).unwrap();
    let actual = run(
        Some(&name),
        &["wslpath", "-u", r"C:\Windows"],
        b"",
        4096,
        TIMEOUT,
    )
    .unwrap();
    assert_eq!(actual.code, Some(0));
    assert_eq!(
        linux,
        std::str::from_utf8(&actual.bytes).unwrap().trim_end()
    );
    assert_eq!(roots.windows(&linux).unwrap(), path);
}
