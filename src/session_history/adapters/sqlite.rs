//! 用系统 SQLite 以只读方式打开，绑定会话 ID；不运行 CLI、不复制数据库。
use super::*;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr,
};

type Handle = *mut c_void;

#[cfg_attr(windows, link(name = "winsqlite3"))]
#[cfg_attr(target_os = "macos", link(name = "sqlite3"))]
unsafe extern "C" {
    fn sqlite3_open_v2(
        name: *const c_char,
        db: *mut Handle,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: Handle) -> c_int;
    fn sqlite3_prepare_v2(
        db: Handle,
        sql: *const c_char,
        n: c_int,
        stmt: *mut Handle,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_text(
        stmt: Handle,
        i: c_int,
        text: *const c_char,
        n: c_int,
        destructor: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> c_int;
    fn sqlite3_step(stmt: Handle) -> c_int;
    fn sqlite3_column_text(stmt: Handle, i: c_int) -> *const u8;
    fn sqlite3_column_bytes(stmt: Handle, i: c_int) -> c_int;
    fn sqlite3_finalize(stmt: Handle) -> c_int;
    fn sqlite3_limit(db: Handle, category: c_int, limit: c_int) -> c_int;
}

pub(super) struct Db(Handle);
pub(super) struct Statement(Handle);

impl Drop for Db {
    fn drop(&mut self) {
        // SAFETY: 仅本对象持有数据库的所有权，query 返回前已销毁 statement。
        unsafe {
            sqlite3_close(self.0);
        }
    }
}
impl Drop for Statement {
    fn drop(&mut self) {
        // SAFETY: 语句只在 query 内创建，且只析构一次。
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}

impl Db {
    pub(super) fn open(file: &Candidate) -> io::Result<Self> {
        file.open()?;
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut sibling = file.path.as_os_str().to_owned();
            sibling.push(suffix);
            let path = PathBuf::from(sibling);
            match fs::symlink_metadata(&path) {
                Ok(m) if m.is_file() && !crate::files::is_link(&m) => {}
                Err(ref e) if e.kind() == io::ErrorKind::NotFound => {}
                _ => return Err(io::ErrorKind::PermissionDenied.into()),
            }
        }
        let path = file.path.as_path();
        #[cfg(target_os = "macos")]
        let physical = crate::platform::paths::physical(path);
        #[cfg(target_os = "macos")]
        let path = physical.as_deref().unwrap_or(path);
        let name = CString::new(path.to_str().ok_or(io::ErrorKind::InvalidInput)?)?;
        // SQLITE_OPEN_NOFOLLOW（SQLite 3.31+）拒绝目录或文件被替换成符号链接。
        let flags = if cfg!(target_os = "macos") {
            1 | 0x0100_0000
        } else {
            1
        };
        let mut db = Self(ptr::null_mut());
        // SAFETY: name 结尾为 NUL；只读标志 SQLITE_OPEN_READONLY，失败也释放可能分配的句柄。
        unsafe {
            if sqlite3_open_v2(name.as_ptr(), &mut db.0, flags, ptr::null()) != 0 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            sqlite3_limit(db.0, 0, transcript::LINE_LIMIT as c_int);
        }
        db.query(c"PRAGMA trusted_schema=OFF", None, &|| true, |_| Ok(true))?;
        db.query(c"PRAGMA temp_store=MEMORY", None, &|| true, |_| Ok(true))?;
        Ok(db)
    }

    pub(super) fn query(
        &self,
        sql: &CStr,
        id: Option<&str>,
        current: &impl Fn() -> bool,
        mut visit: impl FnMut(&Statement) -> io::Result<bool>,
    ) -> io::Result<()> {
        let mut stmt = Statement(ptr::null_mut());
        // SAFETY: SQL 为固定 NUL 结尾字符串。id 绑定 SQLITE_STATIC，借用一直有效至局部 stmt 析构。
        unsafe {
            if sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut stmt.0, ptr::null_mut()) != 0 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if let Some(id) = id
                && sqlite3_bind_text(stmt.0, 1, id.as_ptr().cast(), id.len() as c_int, None) != 0
            {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            loop {
                if !current() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                match sqlite3_step(stmt.0) {
                    100 => {
                        if !visit(&stmt)? {
                            break;
                        }
                    }
                    101 => break,
                    _ => return Err(io::ErrorKind::InvalidData.into()),
                }
            }
        }
        Ok(())
    }
}
impl Statement {
    pub(super) fn text(&self, index: i32) -> String {
        // SAFETY: 只在 SQLITE_ROW 回调读取静态查询的已知列，立即复制，不能跨 step 持有原指针。
        unsafe {
            let p = sqlite3_column_text(self.0, index);
            if p.is_null() {
                return String::new();
            }
            let bytes = sqlite3_column_bytes(self.0, index);
            if bytes <= 0 {
                return String::new();
            }
            String::from_utf8_lossy(std::slice::from_raw_parts(p, bytes as usize)).into_owned()
        }
    }
}

#[cfg(test)]
pub(super) fn fixture(path: &Path, sql: &[&CStr]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let cpath = CString::new(path.to_str().unwrap()).unwrap();
    let mut db = Db(ptr::null_mut());
    // SAFETY: 只在临时测试目录以 READWRITE | CREATE 构造合成数据库。
    unsafe {
        assert_eq!(
            sqlite3_open_v2(cpath.as_ptr(), &mut db.0, 6, ptr::null()),
            0
        );
    }
    for statement in sql {
        db.query(statement, None, &|| true, |_| Ok(true)).unwrap();
    }
}

// Codex and OpenCode share the same local-only, read-only SQLite boundary.
pub(crate) fn codex_goal_row(path: &Path, thread: &str) -> io::Result<Option<(String, String)>> {
    let file = candidate(path)?;
    let db = Db::open(&file)?;
    let mut result = None;
    let sql = c"SELECT substr(goal_id,1,257),substr(status,1,32)
               FROM thread_goals WHERE thread_id=?1 LIMIT 1";
    db.query(sql, Some(thread), &|| true, |row| {
        result = Some((row.text(0), row.text(1)));
        Ok(false)
    })?;
    file.open()?;
    Ok(result)
}

#[test]
fn goal_query_is_read_only_and_bound_to_the_thread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("goals_1.sqlite");
    fixture(&path, &[
        c"CREATE TABLE thread_goals(thread_id TEXT PRIMARY KEY, goal_id TEXT, status TEXT)",
        c"INSERT INTO thread_goals VALUES ('one','goal-a','paused'),('two','goal-b','complete')",
    ]);
    let before = fs::read(&path).unwrap();
    assert_eq!(
        codex_goal_row(&path, "two").unwrap(),
        Some(("goal-b".into(), "complete".into()))
    );
    assert_eq!(codex_goal_row(&path, "other").unwrap(), None);
    assert_eq!(fs::read(path).unwrap(), before);
}
