//! User-approved one-way registration. No file contents, shell settings or credentials.
use crate::{
    Client, View, clean,
    core::{Binding, key},
    projects::Choices,
};
use anyhow::{Context, Result, bail, ensure};
use clim_plugin_sdk::ProjectRef;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread::JoinHandle,
};

#[derive(Default)]
pub struct Sync {
    pub shared: Vec<ProjectRef>,
    pub pending: Vec<ProjectRef>,
    work: Option<JoinHandle<Result<View>>>,
    done: Arc<AtomicUsize>,
    total: usize,
}

fn resolve(path: &str) -> Result<std::path::PathBuf> {
    let original = Path::new(path);
    ensure!(
        original.is_absolute() && !path.starts_with("//") && !path.starts_with("\\\\"),
        "Not a local path"
    );
    let canonical = original.canonicalize().context("Directory unavailable")?;
    ensure!(canonical.is_dir(), "Not a directory");
    Ok(canonical)
}

fn register(c: &Client, rows: &mut Vec<Value>, p: &ProjectRef) -> Result<Value> {
    let path = resolve(&p.path)?;
    let same = |v: &Value| v["path"].as_str().and_then(|s| resolve(s).ok()).as_ref() == Some(&path);
    let mut matches = rows.iter().filter(|v| same(v));
    let existing = matches.next();
    ensure!(matches.next().is_none(), "Ambiguous Core project");
    if let Some(bound) = c.bindings.get(&p.id) {
        ensure!(
            existing.is_some_and(|v| v["id"] == bound.project),
            "Existing binding differs"
        );
    }
    if let Some(v) = existing {
        return Ok(v.clone());
    }
    let v = c.post("/projects", json!({"path":p.path,"name":p.name}))?;
    ensure!(same(&v), "Core path mismatch");
    key(&v["id"])?;
    rows.push(v.clone());
    Ok(v)
}

fn apply(
    mut c: Client,
    pending: Vec<ProjectRef>,
    done: Arc<AtomicUsize>,
    en: bool,
) -> Result<View> {
    c.info()?;
    let mut rows = c
        .get("/projects")?
        .as_array()
        .context("Missing Core projects")?
        .clone();
    let old = rows.len();
    let mut ok = 0;
    let mut failed = vec![];
    for p in pending {
        match register(&c, &mut rows, &p) {
            Ok(v) => {
                let id = key(&v["id"])?;
                c.bindings.entry(p.id).or_insert_with(|| Binding {
                    project: id.into(),
                    name: clean(v["name"].as_str().unwrap_or(&p.name), 68),
                    ..Default::default()
                });
                ok += 1;
            }
            Err(e) => failed.push(format!(
                "{}: {}",
                clean(&p.name, 40),
                clean(&e.to_string(), 72)
            )),
        }
        done.fetch_add(1, Ordering::Relaxed);
    }
    if ok > 0 {
        c.save()
            .context("Core 项目已登记，本地保存失败，请重新同步 / Retry to save bindings")?;
    }
    let added = rows.len() - old;
    let skipped = failed.len();
    let details = clean(&failed.join("; "), 285);
    Ok(View::new(
        if en {
            "Project sync"
        } else {
            "项目同步结果"
        },
        if en {
            format!(
                "Bound {ok} · added {added} · skipped {skipped}\n{details}\nRefresh the phone. Local terminals were not transferred."
            )
        } else {
            format!(
                "绑定 {ok} · 新增目录 {added} · 跳过 {skipped}\n{details}\n请在手机刷新项目。本地终端未转移，可在历史中续聊。"
            )
        },
    ))
}

impl Sync {
    pub fn busy(&self) -> bool {
        self.work.is_some()
    }
    pub fn progress(&mut self, en: bool) -> Result<View> {
        if self.work.as_ref().is_some_and(|w| w.is_finished()) {
            return self
                .work
                .take()
                .context("Missing sync job")?
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Sync stopped")));
        }
        Ok(View::new(
            if en {
                "Syncing projects"
            } else {
                "正在同步项目"
            },
            format!("{} / {}", self.done.load(Ordering::Relaxed), self.total),
        )
        .poll("sync.progress"))
    }
    pub fn handle(
        &mut self,
        c: &mut Client,
        id: &str,
        project: Option<u64>,
        choices: &mut Choices,
        en: bool,
    ) -> Result<View> {
        let mut rows = std::mem::take(&mut self.shared);
        if id.starts_with("workspace.") && id != "workspace.all" {
            ensure!(
                rows.len() == 1 && Some(rows[0].id) == project,
                "项目已变更 / Project changed"
            )
        }
        match id {
            "workspace.route" | "workspace.resume" => {
                let p = rows.pop().context("Missing project")?;
                c.info()?;
                if id == "workspace.route" {
                    choices.mapping(c, p)
                } else {
                    choices.resume(c, &p)
                }
            }
            "workspace.sync" | "workspace.all" => {
                ensure!(
                    c.base.starts_with("http://127.0.0.1:") && !rows.is_empty(),
                    "仅限本机内核 / Local Core only"
                );
                let n = rows.len();
                let preview = clean(
                    &rows
                        .iter()
                        .map(|p| p.path.as_str())
                        .collect::<Vec<_>>()
                        .join(" · "),
                    285,
                );
                self.pending = rows;
                let msg = if en {
                    format!(
                        "Register {n} local projects on this Core. Paired devices can access these directories. Conflicts are skipped.\n{preview}"
                    )
                } else {
                    format!(
                        "在本机内核登记 {n} 个项目。已授权设备可访问这些目录及历史；冲突绑定不会覆盖。\n{preview}"
                    )
                };
                Ok(View::new(
                    if en {
                        "Review project access"
                    } else {
                        "确认项目访问范围"
                    },
                    msg,
                )
                .confirm(
                    "sync.apply",
                    if en {
                        "Register and bind"
                    } else {
                        "登记目录并绑定"
                    },
                ))
            }
            "sync.apply" => {
                let pending = std::mem::take(&mut self.pending);
                ensure!(
                    !pending.is_empty() && c.base.starts_with("http://127.0.0.1:"),
                    "请重新确认 / Confirm again"
                );
                self.total = pending.len();
                self.done = Default::default();
                let done = self.done.clone();
                let client = c.clone();
                self.work = Some(
                    std::thread::Builder::new()
                        .name("register-projects".into())
                        .spawn(move || apply(client, pending, done, en))?,
                );
                self.progress(en)
            }
            _ => bail!("请重新同步 / Retry project sync"),
        }
    }
}

#[test]
fn sync_rejects_missing_and_remote_paths() {
    assert!(resolve("relative/path").is_err());
    assert!(resolve(r"\\host\dir").is_err());
    assert!(resolve("//host/dir").is_err());
    let d = tempfile::tempdir().unwrap();
    assert!(resolve(d.path().to_str().unwrap()).is_ok());
}
