//! OpenCode 与 Codex 共用历史来源的文件校验和系统 SQLite 只读连接。
use super::*;
use crate::sqlite::Connection;

pub(super) fn open(file: &Candidate) -> io::Result<Connection> {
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
    Connection::open_readonly(&file.path, transcript::LINE_LIMIT as i32)
}

pub(crate) fn codex_goal_row(path: &Path, thread: &str) -> io::Result<Option<(String, String)>> {
    let file = candidate(path)?;
    let db = open(&file)?;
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
    crate::sqlite::execute_batch_for_test(
        &path,
        "CREATE TABLE thread_goals(thread_id TEXT PRIMARY KEY, goal_id TEXT, status TEXT);
         INSERT INTO thread_goals VALUES ('one','goal-a','paused'),('two','goal-b','complete');",
    )
    .unwrap();
    let before = fs::read(&path).unwrap();
    assert_eq!(
        codex_goal_row(&path, "two").unwrap(),
        Some(("goal-b".into(), "complete".into()))
    );
    assert_eq!(codex_goal_row(&path, "other").unwrap(), None);
    assert_eq!(fs::read(path).unwrap(), before);
}
