//! 整条链路上查看、暂存并提交一次。
use super::*;
use std::process::Command;

#[tokio::test]
async fn a_remote_repository_can_be_viewed_staged_and_committed() -> Result<()> {
    with_host(|t| {
        let root = t._dirs[1].path().to_owned();
        let git = |args: &[&str]| {
            let out = Command::new("git").arg("-C").arg(&root).args(args).output();
            let out = out.unwrap();
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8(out.stdout).unwrap()
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "Tester"]);
        git(&["config", "user.email", "fixture@example.invalid"]);
        git(&["config", "core.autocrlf", "false"]);
        git(&["config", "commit.gpgsign", "false"]);
        std::fs::write(root.join("说明.md"), "你好\n").unwrap();
        let project = t.project_id.clone();
        let host_id = t.host_id.clone();
        assert!(
            t.engine.saved_hosts()[0]
                .features
                .iter()
                .any(|name| name == "git.v1")
        );
        let mut call = |method: &str, mut params: Value| {
            params["remoteProjectId"] = json!(project);
            let (result, body) = t.host.call(&host_id, method, params, b"").unwrap();
            assert_eq!(result["fault"], Value::Null, "{method}: {result}");
            (result, String::from_utf8(body).unwrap())
        };
        let (state, body) = call("git.status", json!({}));
        assert!(body.ends_with("? 说明.md\0"));
        let edit = json!({
            "file": "说明.md",
            "head": "(initial)",
            "branch": "main",
            "record": "? 说明.md\0",
            "checkedAt": state["checkedAt"],
        });
        call("git.stage", edit.clone());
        let (_, patch) = call("git.diff", json!({ "file": "说明.md", "staged": true }));
        assert!(patch.contains("+你好"));
        let (_, body) = call("git.status", json!({}));
        let record = body.split('\0').find(|r| r.starts_with("1 A.")).unwrap();
        let fields: Vec<_> = record.splitn(9, ' ').collect();
        let entry = format!(":{} {} {} {} A", fields[3], fields[4], fields[6], fields[7]);
        let plan = json!({
            "branch": "main",
            "head": "(initial)",
            "files": [{ "path": "说明.md", "entry": entry }],
            "message": "远程提交",
        });
        let (done, _) = call("git.commit", plan.clone());
        assert_eq!(done["hash"], git(&["rev-parse", "HEAD"]).trim());
        let (_, log) = call("git.log", json!({}));
        assert!(log.contains("远程提交"));

        // 只读设备能看，改动由被控端拒绝。
        t.agent.default_read_only.store(true, Ordering::Release);
        for (method, params) in [("git.stage", edit), ("git.commit", plan)] {
            let err = t.host.call(&t.host_id, method, params, b"").unwrap_err();
            assert_eq!(err.code, ErrorCode::ReadOnly as i32, "{method}");
        }
        let params = json!({ "remoteProjectId": t.project_id });
        t.host.call(&t.host_id, "git.status", params, b"").unwrap();
    })
    .await
}
