//! 系统 SQLite 的薄只读封装。连接不跟随符号链接，所有查询由调用方使用固定 SQL。
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    io,
    path::Path,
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

pub(crate) struct Connection(Handle);
pub(crate) struct Statement(Handle);

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: 仅本对象持有数据库所有权，所有 statement 均已先析构。
        unsafe {
            sqlite3_close(self.0);
        }
    }
}

impl Drop for Statement {
    fn drop(&mut self) {
        // SAFETY: 每条语句只由本对象释放一次。
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}

impl Connection {
    pub(crate) fn open_readonly(path: &Path, max_length: c_int) -> io::Result<Self> {
        #[cfg(target_os = "macos")]
        let physical = crate::platform::paths::physical(path);
        #[cfg(target_os = "macos")]
        let path = physical.as_deref().unwrap_or(path);
        let name = CString::new(path.to_str().ok_or(io::ErrorKind::InvalidInput)?)?;
        // SQLITE_OPEN_NOFOLLOW（SQLite 3.31+）拒绝文件在打开期间被替换为链接。
        let flags = if cfg!(target_os = "macos") {
            1 | 0x0100_0000
        } else {
            1
        };
        let mut handle = ptr::null_mut();
        // SAFETY: name 以 NUL 结尾；SQLITE_OPEN_READONLY 不允许创建或写入数据库。
        let result = unsafe { sqlite3_open_v2(name.as_ptr(), &mut handle, flags, ptr::null()) };
        if result != 0 {
            if !handle.is_null() {
                // SAFETY: sqlite3_open_v2 即使失败也可能分配句柄。
                unsafe {
                    sqlite3_close(handle);
                }
            }
            return Err(io::ErrorKind::InvalidData.into());
        }
        let connection = Self(handle);
        // SAFETY: handle 由本对象独占，category 0 为 SQLITE_LIMIT_LENGTH。
        unsafe {
            sqlite3_limit(connection.0, 0, max_length.max(0));
        }
        for pragma in [
            c"PRAGMA trusted_schema=OFF",
            c"PRAGMA query_only=ON",
            c"PRAGMA temp_store=MEMORY",
        ] {
            connection.query(pragma, None, &|| true, |_| Ok(true))?;
        }
        Ok(connection)
    }

    pub(crate) fn query(
        &self,
        sql: &CStr,
        id: Option<&str>,
        current: &impl Fn() -> bool,
        mut visit: impl FnMut(&Statement) -> io::Result<bool>,
    ) -> io::Result<()> {
        if id.is_some_and(|value| value.len() >= c_int::MAX as usize) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut stmt = Statement(ptr::null_mut());
        // SAFETY: sql 为有 NUL 结尾的固定或本函数存活期内的语句；id 借用至 stmt 析构。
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
    pub(crate) fn text(&self, index: i32) -> String {
        // SAFETY: 仅在 SQLITE_ROW 回调内读取已知列，并立即复制；不跨 step 持有指针。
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
pub(crate) fn execute_batch_for_test(path: &Path, sql: &str) -> io::Result<()> {
    unsafe extern "C" {
        fn sqlite3_exec(
            db: Handle,
            sql: *const c_char,
            callback: Option<
                unsafe extern "C" fn(
                    *mut c_void,
                    c_int,
                    *mut *mut c_char,
                    *mut *mut c_char,
                ) -> c_int,
            >,
            arg: *mut c_void,
            errmsg: *mut *mut c_char,
        ) -> c_int;
    }
    let name = CString::new(path.to_str().ok_or(io::ErrorKind::InvalidInput)?)?;
    let sql = CString::new(sql)?;
    let mut handle = ptr::null_mut();
    // SAFETY: 只用于测试临时目录；READWRITE | CREATE 创建合成数据库。
    let opened = unsafe { sqlite3_open_v2(name.as_ptr(), &mut handle, 2 | 4, ptr::null()) };
    if opened != 0 {
        if !handle.is_null() {
            // SAFETY: 失败打开也可能分配句柄。
            unsafe {
                sqlite3_close(handle);
            }
        }
        return Err(io::ErrorKind::InvalidData.into());
    }
    // SAFETY: 两个 CString 均在本调用期间存活，不读取回调或错误文本。
    let executed =
        unsafe { sqlite3_exec(handle, sql.as_ptr(), None, ptr::null_mut(), ptr::null_mut()) };
    // SAFETY: 连接不再由其他对象持有。
    unsafe {
        sqlite3_close(handle);
    }
    if executed != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}
