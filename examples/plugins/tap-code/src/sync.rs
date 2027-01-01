//! User-approved one-way registration. No file contents, shell settings or credentials.
use crate::{
    Client, View, clean,
    core::{Binding, key},
};
use anyhow::{Context, Result, ensure};
use clim_plugin_sdk::ProjectRef;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread::JoinHandle,
};

#[derive(Default)]
pub struct Sync {
    pub shared: Vec<ProjectRef>,
    work: Option<JoinHandle<Result<View>>>,
    done: Arc<AtomicUsize>,
    total: usize,
}

fn resolve(path: &str) -> Result<PathBuf> {
    let original = Path::new(path);
    ensure!(
        original.is_absolute() && !path.starts_with("//") && !path.starts_with("\\\\"),
        "Not a local path"
    );
    let canonical = original.canonicalize().context("Directory unavailable")?;
    ensure!(canonical.is_dir(), "Not a directory");
    Ok(canonical)
}

// Resolve each Core directory once per batch rather than once per pair of projects.
// None marks ambiguous aliases; never choose a project by its display name.
#[derive(Default)]
struct Directories(HashMap<PathBuf, Option<Value>>);

impl Directories {
    fn load(rows: Value) -> Result<Self> {
        let Value::Array(rows) = rows else {
            anyhow::bail!("内核项目列表无效 / Invalid Core project list")
        };
        let mut index = Self::default();
        for row in rows {
            if let Some(path) = row["path"].as_str().and_then(|raw| resolve(raw).ok()) {
                index
                    .0
                    .entry(path)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(row));
            }
        }
        Ok(index)
    }

    fn register(
        &mut self,
        p: &ProjectRef,
        bound: Option<&Binding>,
        en: bool,
        create: impl FnOnce() -> Result<Value>,
    ) -> Result<(String, String, bool)> {
        let path = resolve(&p.path).context(if en {
            "Local directory unavailable"
        } else {
            "本地目录不可用"
        })?;
        let existing = self
            .0
            .get(&path)
            .map(|v| {
                v.as_ref().context(if en {
                    "Multiple projects use this directory"
                } else {
                    "目录对应多个内核项目，请手动选择"
                })
            })
            .transpose()?;
        if let Some(bound) = bound {
            ensure!(
                existing.is_some_and(|v| v["id"] == bound.project),
                if en {
                    "Different binding retained"
                } else {
                    "已有绑定不一致，已保留原绑定"
                }
            );
        }
        let added = existing.is_none();
        let row = match existing {
            Some(row) => row.clone(),
            None => create()?,
        };
        ensure!(
            row["path"].as_str().and_then(|s| resolve(s).ok()).as_ref() == Some(&path),
            if en {
                "Core path mismatch"
            } else {
                "内核目录已变化，请重新核对"
            }
        );
        let id = key(&row["id"])?.to_owned();
        let name = clean(row["name"].as_str().unwrap_or(&p.name), 68);
        if added {
            self.0.insert(path, Some(row));
        }
        Ok((id, name, added))
    }
}

fn apply(
    mut c: Client,
    pending: Vec<ProjectRef>,
    done: Arc<AtomicUsize>,
    en: bool,
) -> Result<View> {
    c.info()?;
    let mut directories = Directories::load(c.get("/projects")?)?;
    let mut added = 0;
    let mut unchanged = 0;
    let mut ok = 0;
    let mut failed = vec![];
    for p in pending {
        let bound = c.bindings.get(&p.id);
        match directories.register(&p, bound, en, || {
            c.post("/projects", json!({"path":p.path,"name":p.name}))
        }) {
            Ok((project, name, created)) => {
                added += usize::from(created);
                unchanged += usize::from(bound.is_some());
                c.bindings.entry(p.id).or_insert_with(|| Binding {
                    project,
                    name,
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
    if ok > unchanged {
        c.save()
            .context("Core 项目已登记，本地保存失败，请重试 / Retry to save bindings")?;
    }
    let skipped = failed.len();
    let details = if skipped == 0 {
        String::new()
    } else {
        format!("\n{}", clean(&failed.join("; "), 200))
    };
    Ok(View::new(
        if en {
            "Project registration"
        } else {
            "项目登记结果"
        },
        if en {
            format!(
                "Bound {ok} · added {added} · skipped {skipped} · already bound {unchanged}{details}\nRefresh projects on your phone."
            )
        } else {
            format!(
                "绑定 {ok} · 新增目录 {added} · 跳过 {skipped} · 已绑定 {unchanged}{details}\n请在手机端刷新项目列表。"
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
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Registration stopped")));
        }
        Ok(View::new(
            if en {
                "Registering projects"
            } else {
                "正在登记项目"
            },
            format!("{} / {}", self.done.load(Ordering::Relaxed), self.total),
        )
        .poll("sync.progress"))
    }
    pub fn start(&mut self, c: &Client, project: Option<u64>, all: bool, en: bool) -> Result<View> {
        let pending = std::mem::take(&mut self.shared);
        ensure!(!self.busy(), "正在登记，请稍候 / Registration in progress");
        ensure!(
            c.base.starts_with("http://127.0.0.1:"),
            "仅限本机内核 / Local Core only"
        );
        let mut seen = HashSet::new();
        ensure!(
            !pending.is_empty() && pending.iter().all(|p| seen.insert(p.id)),
            "请选择不重复的项目 / Select distinct projects"
        );
        ensure!(
            all || (pending.len() == 1 && Some(pending[0].id) == project),
            "项目已变更 / Project changed"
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
}

#[test]
fn bulk_sync_reuses_aliases_and_preserves_conflicts_without_reposting() -> Result<()> {
    let root = tempfile::tempdir()?;
    let p = ProjectRef {
        id: 7,
        name: "demo".to_owned(),
        path: root.path().to_str().unwrap().to_owned(),
        group: Vec::new(),
        tool: None,
        icon: None,
        color: None,
    };
    let registered = json!({"id":"existing","name":"phone","path":p.path});
    let mut dirs = Directories::load(json!([]))?;
    let first = dirs.register(&p, None, false, || Ok(registered.clone()))?;
    assert_eq!(first, ("existing".to_owned(), "phone".to_owned(), true));
    let mut second = p.clone();
    second.id = 8;
    second.path = format!("{}/.", p.path);
    let reused = dirs.register(&second, None, false, || panic!("duplicate POST"))?;
    assert_eq!(reused, ("existing".to_owned(), "phone".to_owned(), false));
    let bound = Binding {
        project: "other".into(),
        ..Binding::default()
    };
    let error = dirs
        .register(&p, Some(&bound), false, || panic!("conflicting POST"))
        .unwrap_err();
    assert!(error.to_string().contains("已保留原绑定"));
    let mut duplicates = Directories::load(json!([registered,{"id":"alias","path":second.path}]))?;
    assert!(
        duplicates
            .register(&p, None, true, || panic!("ambiguous POST"))
            .is_err()
    );
    Ok(())
}

#[test]
fn mismatched_or_invalid_core_response_cannot_poison_batch() -> Result<()> {
    let local = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let p = ProjectRef {
        id: 1,
        name: "same".into(),
        path: local.path().to_str().unwrap().to_owned(),
        group: Vec::new(),
        tool: None,
        icon: None,
        color: None,
    };
    let mut dirs = Directories::load(json!([{"id":"other","name":p.name,"path":other.path()}]))?;
    for bad in [
        json!({"id":"other","path":other.path()}),
        json!({"id":"bad/id","path":p.path}),
    ] {
        assert!(dirs.register(&p, None, true, || Ok(bad)).is_err());
    }
    let registered = dirs.register(&p, None, true, || Ok(json!({"id":"valid","path":p.path})))?;
    assert_eq!(registered, ("valid".into(), "same".into(), true));
    Ok(())
}

#[test]
fn sync_rejects_missing_and_remote_paths() {
    assert!(resolve("relative/path").is_err());
    assert!(resolve(r"\\host\dir").is_err());
    assert!(resolve("//host/dir").is_err());
    let d = tempfile::tempdir().unwrap();
    assert!(resolve(d.path().to_str().unwrap()).is_ok());
}
