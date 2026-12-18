//! 用系统 SQLite 以只读方式打开，绑定会话 ID；不运行 CLI、不复制数据库。
use super::*;
use serde_json::Value;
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

struct Db(Handle);
struct Statement(Handle);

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
    fn open(file: &Candidate) -> io::Result<Self> {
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

    fn query(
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
    fn text(&self, index: i32) -> String {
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

fn valid_id(id: &str) -> bool {
    id.strip_prefix("ses_").is_some_and(|s| {
        !s.is_empty() && s.len() <= 256 && s.bytes().all(|c| c.is_ascii_alphanumeric())
    })
}

pub(super) fn catalog(file: Candidate, current: &impl Fn() -> bool) -> io::Result<Vec<Entry>> {
    let db = Db::open(&file)?;
    let mut rows = Vec::new();
    let sql = c"SELECT s.id,s.directory,s.title,s.time_updated,
                    (SELECT count(*) FROM message m WHERE m.session_id=s.id)
              FROM session s ORDER BY s.time_updated DESC LIMIT 8193";
    db.query(sql, None, current, |row| {
        let id = row.text(0);
        if !valid_id(&id) {
            return Ok(true);
        }
        let data = Conversation {
            id,
            cwd: row.text(1),
            title: row.text(2),
            ..Default::default()
        };
        let updated = row.text(3).parse().ok().and_then(formats::epoch);
        let count = row.text(4).parse().unwrap_or_default();
        if let Some(entry) = data.entry(
            Kind::OpenCode,
            &file.path,
            file.clone(),
            updated,
            Some(count),
        ) {
            rows.push(entry);
        }
        Ok(true)
    })?;
    file.open()?;
    Ok(rows)
}

pub(super) fn read(item: &Entry, current: &impl Fn() -> bool) -> io::Result<Conversation> {
    let id = item
        .native_id
        .as_deref()
        .filter(|s| valid_id(s))
        .ok_or(io::ErrorKind::InvalidData)?;
    let db = Db::open(&item.file)?;
    let mut data = Conversation::default();
    let mut last = String::new();
    let mut count = 0;
    let sql = c"SELECT m.id,m.data,m.time_created,p.data
              FROM message m JOIN part p ON p.message_id=m.id AND p.session_id=m.session_id
              WHERE m.session_id=?1 ORDER BY m.time_created,m.id,p.time_created,p.id LIMIT 120001";
    db.query(sql, Some(id), current, |row| {
        count += 1;
        if count > 120_000 {
            data.partial = true;
            return Ok(false);
        }
        let mid = row.text(0);
        let Ok(msg) = serde_json::from_str::<Value>(&row.text(1)) else {
            data.partial = true;
            return Ok(true);
        };
        let Ok(part) = serde_json::from_str::<Value>(&row.text(3)) else {
            data.partial = true;
            return Ok(true);
        };
        let time = row.text(2).parse().ok().and_then(formats::epoch);
        match formats::string(&part, &["type"]) {
            "text" if part["synthetic"] != true => {
                let role = match formats::string(&msg, &["role"]) {
                    "user" => Role::User,
                    "assistant" => Role::Assistant,
                    _ => return Ok(true),
                };
                let text = formats::string(&part, &["text"]);
                if mid == last
                    && let Some(prev) = data.messages.last_mut()
                    && prev.role == role
                {
                    if data.bytes + text.len() > MAX_BYTES {
                        data.partial = true;
                        return Ok(false);
                    }
                    prev.text.push_str(text);
                    data.bytes += text.len();
                } else {
                    data.push(role, time, "", text.to_owned());
                }
                last = mid;
            }
            "tool" => {
                let state = &part["state"];
                let name = formats::string(&part, &["tool", "name"]);
                let input = state.get("input").unwrap_or(&part["input"]);
                data.push(Role::Call, time, name, formats::display(input));
                data.push(Role::Result, time, name, formats::display(&state["output"]));
                data.push(Role::Error, time, name, formats::display(&state["error"]));
            }
            _ => {}
        }
        Ok(!data.full)
    })?;
    item.file.open()?;
    Ok(data)
}

#[test]
fn sqlite_reads_two_sessions_without_cross_contamination() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("中文 历史/opencode.db");
    fs::create_dir(path.parent().unwrap()).unwrap();
    let cpath = CString::new(path.to_str().unwrap()).unwrap();
    {
        let mut db = Db(ptr::null_mut());
        // SAFETY: 只在临时测试目录以 READWRITE | CREATE 构造合成数据库。
        unsafe {
            assert_eq!(
                sqlite3_open_v2(cpath.as_ptr(), &mut db.0, 6, ptr::null()),
                0
            );
        }
        for sql in [
            c"CREATE TABLE session(id,directory,title,time_updated)",
            c"CREATE TABLE message(id,session_id,time_created,data)",
            c"CREATE TABLE part(id,session_id,message_id,time_created,data)",
            c"INSERT INTO session VALUES ('ses_A','demo','a',100),('ses_B','demo','b',101)",
            c"INSERT INTO message VALUES ('m1','ses_A',100,'{\"role\":\"user\"}'),('m2','ses_B',101,'{\"role\":\"assistant\"}')",
            c"INSERT INTO part VALUES ('p1','ses_A','m1',100,'{\"type\":\"text\",\"text\":\"alpha\"}'),('p2','ses_B','m2',101,'{\"type\":\"text\",\"text\":\"beta\"}')"
        ]{db.query(sql,None,&||true,|_|Ok(true)).unwrap();}
    }
    let before = fs::read(&path).unwrap();
    let (rows, stats) = super::scan(Kind::OpenCode, &path, vec![], &|| true);
    assert_eq!(stats.shown, 2);
    assert_ne!(rows[0].id, rows[1].id);
    assert_eq!(
        super::read(&rows[0], &|| true).unwrap().messages[0].text,
        "beta"
    );
    assert_eq!(
        super::read(&rows[1], &|| true).unwrap().messages[0].text,
        "alpha"
    );
    assert!(
        super::search(&rows[0], "alpha", &|| true)
            .unwrap()
            .is_none()
    );
    assert!(super::read(&rows[1], &|| false).is_err());
    assert!(!rows[0].can_resume());
    assert_eq!(before, fs::read(&path).unwrap());
    #[cfg(target_os = "macos")]
    {
        std::os::unix::fs::symlink(&path, path.with_file_name("opencode.db-wal")).unwrap();
        assert!(super::read(&rows[0], &|| true).is_err());
        assert!(
            super::scan(Kind::OpenCode, &path, vec![], &|| true)
                .1
                .unavailable
        );
    }
}
