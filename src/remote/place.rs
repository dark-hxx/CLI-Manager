//! 远程项目里的位置，与只在本进程内有意义的虚拟路径互转。
//!
//! 文件、Git 等界面到处用 `PathBuf` 标识目录。给远程项目一个虚拟根，界面代码就能沿用，
//! 只在真正读写时按 [`Place::parse`] 分流。虚拟根选在不可能存在的位置：Windows 上
//! `\\?\clim-remote` 不是设备名，其他系统上 `/dev/null` 不是目录，漏判时本机读写必然失败。
use super::link::{Link, Reply};
use crate::plugins::remote_bridge::{ErrorCode, RpcError};
use serde_json::{Value, json};
use std::{
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};

#[cfg(windows)]
const BASE: &str = r"\\?\clim-remote";
#[cfg(not(windows))]
const BASE: &str = "/dev/null/clim-remote";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Place {
    pub plugin_id: String,
    pub host_id: String,
    pub project_id: String,
    /// 相对项目根的路径，一律用 `/` 分隔；空串表示根。
    pub rel: String,
}

impl Place {
    pub(crate) fn path(&self) -> PathBuf {
        // 直接拼字符串：`push` 遇到 `C:` 开头的名字会把整条路径换成本机盘符。
        let mut path = BASE.to_owned();
        let ids = [&self.plugin_id, &self.host_id, &self.project_id].map(|id| encode(id));
        let names = self.rel.split('/').filter(|part| !part.is_empty());
        for part in ids.iter().map(String::as_str).chain(names) {
            path.push(std::path::MAIN_SEPARATOR);
            path.push_str(part);
        }
        path.into()
    }

    /// 目录里的一项。名字来自对端，可能在本机系统上不合法，此时返回 `None`。
    pub(crate) fn child(&self, name: &str) -> Option<Self> {
        let mut parts = Path::new(name).components();
        let single = matches!(
            (parts.next(), parts.next()),
            (Some(Component::Normal(part)), None) if part == name
        );
        if !single || name.contains('\0') {
            return None;
        }
        let rel = if self.rel.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.rel)
        };
        Some(Self {
            rel,
            ..self.clone()
        })
    }

    /// 不是远程路径时返回 `None`，调用方按本机路径处理。
    pub(crate) fn parse(path: &Path) -> Option<Self> {
        // Windows 上虚拟根整段是路径前缀，剥掉后还剩一个根分隔符。
        let mut parts = path
            .strip_prefix(BASE)
            .ok()?
            .components()
            .skip_while(|part| matches!(part, Component::RootDir));
        let mut id = || match parts.next()? {
            Component::Normal(part) => decode(part.to_str()?),
            _ => None,
        };
        let (plugin_id, host_id, project_id) = (id()?, id()?, id()?);
        let mut rel = String::new();
        for part in parts {
            let Component::Normal(part) = part else {
                return None;
            };
            if !rel.is_empty() {
                rel.push('/');
            }
            rel.push_str(part.to_str()?);
        }
        Some(Self {
            plugin_id,
            host_id,
            project_id,
            rel,
        })
    }

    pub(crate) fn root(&self) -> Self {
        Self {
            rel: String::new(),
            ..self.clone()
        }
    }

    pub(crate) fn link(&self) -> Result<Link, RpcError> {
        Link::find(&self.plugin_id, &self.host_id)
            .ok_or_else(|| RpcError::new(ErrorCode::HostOffline, "remote host is not available"))
    }

    /// 对这个位置发起调用，自动带上项目与相对路径。只能在后台线程用。
    pub(crate) fn call(
        &self,
        method: &str,
        params: Value,
        body: &[u8],
        timeout: Duration,
    ) -> Result<Reply, RpcError> {
        self.call_until(method, params, body, timeout, &AtomicBool::new(false))
    }

    /// 同 [`Self::call`]，`stop` 置位后尽快返回 `Cancelled`。
    pub(crate) fn call_until(
        &self,
        method: &str,
        mut params: Value,
        body: &[u8],
        timeout: Duration,
        stop: &AtomicBool,
    ) -> Result<Reply, RpcError> {
        if params.is_null() {
            params = json!({});
        }
        params["remoteProjectId"] = json!(self.project_id);
        if params.get("path").is_none() {
            params["path"] = json!(self.rel);
        }
        self.link()?.call_until(method, params, body, timeout, stop)
    }
}

/// 路径是否指向远程项目，包括无法解析的残缺路径。
pub(crate) fn is_remote(path: &Path) -> bool {
    path.starts_with(BASE)
}

/// 编号来自对端，不能让它改变路径层级。带上标记后，用 `..` 退出项目得到的普通名字不会被当成编号。
fn encode(id: &str) -> String {
    let mut out = String::with_capacity(id.len() + 1);
    out.push('@');
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02x}"));
        }
    }
    out
}

fn decode(raw: &str) -> Option<String> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.strip_prefix('@')?.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hex = [bytes.next()?, bytes.next()?];
        out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(project_id: &str, rel: &str) -> Place {
        Place {
            plugin_id: "fardock.clim-remote".into(),
            host_id: "h-1".into(),
            project_id: project_id.into(),
            rel: rel.into(),
        }
    }

    #[test]
    fn places_survive_the_round_trip_through_a_path() {
        for (project, rel) in [
            ("p-1", ""),
            ("p-1", "src/main.rs"),
            ("p-1", "文档/说明 (1).md"),
            ("../..", "a"),
            ("..", ""),
            (r"C:\work/%41", "a/b"),
        ] {
            let here = place(project, rel);
            let path = here.path();
            assert!(is_remote(&path));
            assert_eq!(Place::parse(&path), Some(here), "{path:?}");
        }
        let joined = place("p", "").path().join("src/lib.rs");
        assert_eq!(Place::parse(&joined).unwrap().rel, "src/lib.rs");
        let parent = joined.parent().unwrap();
        assert_eq!(Place::parse(parent).unwrap().rel, "src");
    }

    #[test]
    fn names_from_the_remote_side_cannot_leave_the_directory() {
        let dir = place("p", "a");
        assert_eq!(dir.child("b c.txt").unwrap().rel, "a/b c.txt");
        assert_eq!(place("p", "").child(".env").unwrap().rel, ".env");
        for name in ["", ".", "..", "x/y", "x/", "/x", "../x", "a\0b"] {
            assert!(dir.child(name).is_none(), "{name:?}");
        }
        #[cfg(windows)]
        for name in ["C:x", r"x\y", r"\\?\C:"] {
            assert!(dir.child(name).is_none(), "{name:?}");
        }
        assert!(is_remote(&place("p", "C:x").path()));
    }

    #[test]
    fn local_and_escaping_paths_are_not_remote_places() {
        assert!(Place::parse(Path::new("src/main.rs")).is_none());
        assert!(Place::parse(&std::env::temp_dir()).is_none());
        assert!(Place::parse(Path::new(BASE)).is_none());
        assert!(Place::parse(&place("p", "").path().join("..").join("x")).is_none());
    }

    /// 漏判时必须失败，不能在本机建出同名目录。
    #[test]
    fn the_virtual_root_never_reaches_the_local_disk() {
        let dir = place("p", "a").path();
        assert!(std::fs::create_dir_all(&dir).is_err());
        assert!(std::fs::write(dir.join("x"), b"x").is_err());
        assert!(std::fs::read_dir(&dir).is_err());
        assert!(!dir.exists());
        let up = dir.join("..").join("..").join("..").join("..").join("x");
        assert!(std::fs::write(up, b"x").is_err());
    }
}
