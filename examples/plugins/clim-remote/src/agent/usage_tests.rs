use super::*;
use serde_json::{Value, json};
use std::io::Write;

const BEFORE: &str = "2026-12-31T10:00:00Z";
const TODAY: &str = "2027-01-01T10:00:00.123Z";

fn day() -> Range<Timestamp> {
    "2027-01-01T00:00:00Z".parse().unwrap().."2027-01-02T00:00:00Z".parse().unwrap()
}

struct Fixture {
    dir: tempfile::TempDir,
    cache: Cache,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for name in ["project", "project-two", "codex", "claude"] {
            fs::create_dir(dir.path().join(name)).unwrap();
        }
        Self {
            dir,
            cache: Cache::default(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn write(&self, name: &str, lines: &[Value]) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = File::options()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
        touch(&file, "2027-01-01T12:00:00Z");
    }

    fn today(&self) -> Usage {
        let roots = [
            (Tool::Codex, self.path("codex")),
            (Tool::Claude, self.path("claude")),
            (Tool::Claude, self.path("missing")),
        ];
        self.cache
            .today(&roots, &self.path("project"), &day(), &|| false)
            .unwrap()
    }
}

/// 与 `day()` 的日期保持一致，不受运行测试时的时间影响。
fn touch(file: &File, at: &str) {
    file.set_modified(at.parse::<Timestamp>().unwrap().into())
        .unwrap();
}

fn head(cwd: &Path) -> Value {
    json!({ "type": "session_meta", "payload": { "id": "x", "cwd": cwd } })
}

fn turn(model: &str) -> Value {
    json!({ "type": "turn_context", "payload": { "model": model } })
}

fn total(at: &str, input: u64, cached: u64, output: u64) -> Value {
    json!({ "timestamp": at, "type": "event_msg", "payload": { "type": "token_count", "info": {
        "total_token_usage": {
            "input_tokens": input, "cached_input_tokens": cached, "output_tokens": output,
        },
    }}})
}

fn reply(at: &str, cwd: &Path, id: &str, tokens: [u64; 4]) -> Value {
    json!({ "timestamp": at, "type": "assistant", "cwd": cwd, "requestId": "r", "message": {
        "role": "assistant", "id": id, "model": "claude-x", "usage": {
            "input_tokens": tokens[0], "output_tokens": tokens[1],
            "cache_read_input_tokens": tokens[2], "cache_creation_input_tokens": tokens[3],
        },
    }})
}

#[test]
fn codex_counts_only_what_was_added_today() {
    let f = Fixture::new();
    f.write(
        "codex/2026/12/31/rollout-a.jsonl",
        &[
            head(&f.path("project")),
            turn("gpt-x"),
            total(BEFORE, 100, 40, 10),
            total(TODAY, 160, 60, 15),
            // 重复上报同一累计值不能再算一次。
            total(TODAY, 160, 60, 15),
            turn("gpt-y"),
            total(TODAY, 170, 60, 20),
        ],
    );
    let usage = f.today();
    assert_eq!((usage.sessions, usage.partial), (1, false));
    assert_eq!(usage.rows["gpt-x"], [40, 5, 20, 0]);
    assert_eq!(usage.rows["gpt-y"], [10, 5, 0, 0]);
}

#[test]
fn claude_keeps_the_last_report_of_each_reply() {
    let f = Fixture::new();
    let project = f.path("project");
    let mut side = reply(TODAY, &project, "side", [9; 4]);
    side["isSidechain"] = true.into();
    f.write(
        "claude/p/s.jsonl",
        &[
            reply(BEFORE, &project, "old", [7; 4]),
            reply(TODAY, &project, "a", [1, 1, 1, 1]),
            reply(TODAY, &project, "a", [1, 5, 2, 3]),
            reply(TODAY, &project, "b", [10, 20, 30, 40]),
            side,
        ],
    );
    f.write(
        "claude/p/s/subagents/agent.jsonl",
        &[reply(TODAY, &project, "c", [100; 4])],
    );
    let usage = f.today();
    assert_eq!((usage.sessions, usage.partial), (1, false));
    assert_eq!(usage.rows["claude-x"], [11, 25, 32, 43]);
}

#[test]
fn other_projects_and_idle_sessions_are_left_out() {
    let f = Fixture::new();
    for (name, cwd) in [
        ("sibling", f.path("project-two")),
        ("parent", f.dir.path().to_owned()),
    ] {
        f.write(
            &format!("claude/{name}/{name}.jsonl"),
            &[reply(TODAY, &cwd, "a", [5; 4])],
        );
    }
    f.write(
        "claude/p/idle.jsonl",
        &[reply(BEFORE, &f.path("project"), "a", [5; 4])],
    );
    assert_eq!(f.today(), Usage::default());
}

#[test]
fn a_growing_log_is_read_again_and_an_unfinished_line_waits() {
    let f = Fixture::new();
    let project = f.path("project");
    let log = "claude/p/s.jsonl";
    f.write(log, &[reply(TODAY, &project, "a", [1; 4])]);
    assert_eq!(f.today().rows["claude-x"], [1; 4]);
    assert_eq!(f.today().rows["claude-x"], [1; 4], "from the cache");

    let next = reply(TODAY, &project, "b", [2; 4]).to_string();
    let (first, rest) = next.split_at(60);
    let mut file = File::options().append(true).open(f.path(log)).unwrap();
    write!(file, "{first}").unwrap();
    touch(&file, "2027-01-01T12:00:01Z");
    let usage = f.today();
    assert_eq!(
        (usage.rows["claude-x"], usage.partial),
        ([1; 4], false),
        "half a line is not an error"
    );
    writeln!(file, "{rest}").unwrap();
    touch(&file, "2027-01-01T12:00:02Z");
    assert_eq!(f.today().rows["claude-x"], [3; 4]);
}

#[test]
fn damaged_records_and_missing_times_are_reported_as_partial() {
    let f = Fixture::new();
    let project = f.path("project");
    let mut undated = reply(TODAY, &project, "b", [2; 4]);
    undated.as_object_mut().unwrap().remove("timestamp");
    f.write(
        "claude/p/s.jsonl",
        &[reply(TODAY, &project, "a", [1; 4]), undated],
    );
    let usage = f.today();
    assert_eq!((usage.rows["claude-x"], usage.partial), ([1; 4], true));
}

#[test]
fn oversized_lines_are_skipped_without_losing_the_rest() {
    let f = Fixture::new();
    let project = f.path("project");
    let picture = json!({ "type": "user", "cwd": project, "message": {
        "role": "user", "content": "x".repeat(MAX_LINE as usize * 2) }});
    f.write(
        "claude/p/s.jsonl",
        &[
            json!({ "type": "attachment", "cwd": project }),
            picture,
            reply(TODAY, &project, "a", [1; 4]),
        ],
    );
    let usage = f.today();
    assert_eq!((usage.rows["claude-x"], usage.partial), ([1; 4], false));
}

#[test]
fn a_cancelled_count_returns_nothing() {
    let f = Fixture::new();
    f.write(
        "claude/p/s.jsonl",
        &[reply(TODAY, &f.path("project"), "a", [1; 4])],
    );
    let roots = [(Tool::Claude, f.path("claude"))];
    let project = f.path("project");
    assert_eq!(f.cache.today(&roots, &project, &day(), &|| true), None);
}
