use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::git) struct CommitPlan {
    pub branch: String,
    pub files: Vec<Change>,
    pub(super) head: String,
    // Exact old/new modes and object IDs, not worktree bytes or just path names.
    pub(super) expected: HashMap<PathBuf, String>,
}

fn checked(command: &mut Command, stop: &AtomicBool) -> Result<Output> {
    let result = run(command, stop)?;
    if result.code != Some(0) || result.clipped {
        return Err(Fault::CommitFailed);
    }
    Ok(result)
}

fn oid(command: &mut Command, stop: &AtomicBool) -> Result<String> {
    let out = checked(command, stop)?;
    let hash = std::str::from_utf8(&out.bytes)
        .map_err(|_| Fault::CommitFailed)?
        .trim();
    if !valid_hash(hash) {
        return Err(Fault::CommitFailed);
    }
    Ok(hash.to_owned())
}

fn check_state(dir: &Path, stop: &AtomicBool) -> Result<()> {
    let out = checked(git(dir)?.args(["rev-parse", "--absolute-git-dir"]), stop)?;
    let path = std::str::from_utf8(&out.bytes).map_err(|_| Fault::InvalidPath)?;
    let path = path.trim_end_matches(['\r', '\n']);
    let names = [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "REBASE_HEAD",
        "BISECT_START",
        "rebase-apply",
        "rebase-merge",
        "sequencer",
        "index.lock",
        "HEAD.lock",
    ];
    if let Some(place) = wsl::place(dir) {
        if wsl::busy(&place, path, &names)? {
            return Err(Fault::CommitState);
        }
    } else {
        let git_dir = Path::new(path);
        if !git_dir.is_absolute() || !git_dir.is_dir() {
            return Err(Fault::InvalidPath);
        }
        for name in names {
            if !matches!(git_dir.join(name).symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            {
                return Err(Fault::CommitState);
            }
        }
    }
    let signing = run(
        git(dir)?.args(["config", "--bool", "--get", "commit.gpgsign"]),
        stop,
    )?;
    if !(signing.code == Some(1) || signing.code == Some(0) && signing.bytes == b"false\n") {
        return Err(Fault::CommitState);
    }
    Ok(())
}

impl CommitPlan {
    pub(in crate::git) fn prepare(status: &Snapshot) -> Result<Self> {
        if status.clipped || status.subproject {
            return Err(Fault::CommitScope);
        }
        if matches!(status.branch.as_str(), "" | "(detached)")
            || !(status.initial || valid_hash(&status.head))
        {
            return Err(Fault::CommitState);
        }
        let mut files = Vec::new();
        let mut expected = HashMap::new();
        for item in &status.items {
            let Item::File(change) = item else { continue };
            if change.mark == "U" {
                return Err(Fault::CommitScope);
            }
            if change.group != Group::Staged {
                continue;
            }
            let path = &change.path;
            let record = status
                .records
                .get(path)
                .and_then(|s| s.split_terminator('\0').find(|r| r.starts_with("1 ")))
                .ok_or(Fault::CommitScope)?;
            let fields: Vec<_> = record.splitn(9, ' ').collect();
            if fields.len() != 9
                || !valid_path(path)
                || path.to_string_lossy().chars().any(char::is_control)
                || !matches!(change.mark, "M" | "A" | "D")
                || !fields[3..5]
                    .iter()
                    .all(|m| matches!(*m, "100644" | "100755" | "000000"))
                || !valid_hash(fields[6])
                || !valid_hash(fields[7])
            {
                return Err(Fault::CommitScope);
            }
            let entry = format!(
                ":{} {} {} {} {}",
                fields[3], fields[4], fields[6], fields[7], change.mark
            );
            expected.insert(path.clone(), entry);
            files.push(change.clone());
        }
        if files.is_empty() {
            return Err(Fault::CommitScope);
        }
        Ok(Self {
            branch: status.branch.clone(),
            head: status.head.clone(),
            files,
            expected,
        })
    }

    fn verify(&self, dir: &Path, stop: &AtomicBool) -> Result<()> {
        let fresh = scan(dir, stop)?;
        if Self::prepare(&fresh).as_ref() != Ok(self) {
            return Err(Fault::Changed);
        }
        check_state(dir, stop)
    }

    // Compare the immutable candidate tree with the approved entries, including any
    // gitlink hidden by status. No branch moves until every entry has matched.
    fn verify_tree(&self, dir: &Path, hash: &str, stop: &AtomicBool) -> Result<()> {
        let out = checked(
            git(dir)?.args([
                "diff-tree",
                "--root",
                "--raw",
                "--no-commit-id",
                "-r",
                "-z",
                "--no-abbrev",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                "--ignore-submodules=none",
                hash,
                "--",
            ]),
            stop,
        )?;
        let mut expected = self.expected.clone();
        let mut fields = fields(&out, 0)?;
        while let Some(entry) = fields.next() {
            let name = fields.next().ok_or(Fault::Changed)?;
            let path = std::str::from_utf8(name).map_err(|_| Fault::Changed)?;
            if expected
                .remove(Path::new(path))
                .is_none_or(|data| data.as_bytes() != entry)
            {
                return Err(Fault::Changed);
            }
        }
        if !expected.is_empty() {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    pub(in crate::git) fn apply(
        &self,
        dir: &Path,
        message: &str,
        stop: &AtomicBool,
    ) -> Result<String> {
        let subject = message.trim();
        if subject.is_empty()
            || subject.chars().any(char::is_control)
            || subject.chars().count() > 256
        {
            return Err(Fault::CommitFailed);
        }
        if let Some(place) = Place::parse(dir) {
            return remote::commit(&place, self, subject, stop);
        }
        self.verify(dir, stop)?;
        for key in ["user.name", "user.email"] {
            let setting = run(git(dir)?.args(["config", "--get", key]), stop)?;
            if setting.code != Some(0)
                || setting.clipped
                || setting.bytes.iter().all(u8::is_ascii_whitespace)
            {
                return Err(Fault::Identity);
            }
        }
        // write-tree may refresh the index cache. Do not kill a lock holder on UI blur.
        let tree = oid(git(dir)?.arg("write-tree"), &AtomicBool::new(false))?;
        let mut command = git(dir)?;
        command.args([
            "-c",
            "user.useConfigOnly=true",
            "-c",
            "commit.gpgSign=false",
            "commit-tree",
            "--no-gpg-sign",
            &tree,
        ]);
        if valid_hash(&self.head) {
            command.args(["-p", &self.head]);
        }
        let hash = oid(command.args(["-m", subject]), stop)?;
        self.verify_tree(dir, &hash, stop)?;
        self.verify(dir, stop)?;
        let branch = format!("refs/heads/{}", self.branch);
        let old = if valid_hash(&self.head) {
            self.head.clone()
        } else {
            "0".repeat(hash.len())
        };
        let mut update = git(dir)?;
        update.args([
            "update-ref",
            "--no-deref",
            "-m",
            "CLI-Manager local commit",
            &branch,
            &hash,
            &old,
        ]);
        if stop.load(Ordering::Relaxed) {
            return Err(Fault::Changed);
        }
        // Git compares the old SHA and takes the ref lock in the same transaction.
        checked(&mut update, &AtomicBool::new(false))?;
        Ok(hash)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{repo, setup};
    use super::*;

    fn configure(dir: &Path) {
        setup(dir, &["config", "user.name", "Tester"]);
        setup(dir, &["config", "user.email", "fixture@example.invalid"]);
    }

    fn review(dir: &Path) -> CommitPlan {
        CommitPlan::prepare(&scan(dir, &AtomicBool::default()).unwrap()).unwrap()
    }

    #[test]
    fn local_commit_uses_only_the_approved_index_including_unborn_head() {
        let repo = repo();
        let dir = repo.path();
        let stop = AtomicBool::default();
        configure(dir);
        let file = dir.join("tracked");
        fs::write(&file, "staged").unwrap();
        setup(dir, &["add", "--", "tracked"]);
        fs::write(&file, "unstaged").unwrap();
        fs::write(dir.join("other"), "not staged").unwrap();
        let plan = review(dir);
        assert_eq!(plan.files.len(), 1);
        assert_eq!(plan.apply(dir, " ", &stop), Err(Fault::CommitFailed));
        let first = plan.apply(dir, "初次提交", &stop).unwrap();
        assert_eq!(
            checked(git(dir).unwrap().args(["show", "HEAD:tracked"]), &stop)
                .unwrap()
                .bytes,
            b"staged"
        );
        let status = scan(dir, &stop).unwrap();
        assert_eq!(status.head, first);
        assert_eq!(status.marks[Path::new("other")], "?");
        assert_eq!(status.marks[Path::new("tracked")], "M");
        assert!(CommitPlan::prepare(&status).is_err());
        setup(dir, &["add", "--", "tracked"]);
        let follow = review(dir);
        let second = follow.apply(dir, "next", &stop).unwrap();
        assert_eq!(follow.apply(dir, "duplicate", &stop), Err(Fault::Changed));
        let log = history(dir, None, &stop).unwrap();
        assert_eq!(log.commits[0].hash, second);
        assert_eq!(log.commits[0].parents, [first]);
        assert_eq!(log.commits[1].subject, "初次提交");
    }

    #[test]
    fn changed_index_merge_signing_and_missing_identity_do_not_advance_branch() {
        let repo = repo();
        let dir = repo.path();
        let stop = AtomicBool::default();
        fs::write(dir.join("a"), "one").unwrap();
        setup(dir, &["add", "a"]);
        let plan = review(dir);
        assert_eq!(plan.apply(dir, "test", &stop), Err(Fault::Identity));
        configure(dir);
        let merge = dir.join(".git/MERGE_HEAD");
        fs::write(&merge, "").unwrap();
        assert_eq!(plan.apply(dir, "test", &stop), Err(Fault::CommitState));
        fs::remove_file(merge).unwrap();
        setup(dir, &["config", "commit.gpgsign", "true"]);
        assert_eq!(plan.apply(dir, "test", &stop), Err(Fault::CommitState));
        setup(dir, &["config", "--unset", "commit.gpgsign"]);
        fs::write(dir.join("a"), "two").unwrap();
        setup(dir, &["add", "a"]);
        assert_eq!(plan.apply(dir, "test", &stop), Err(Fault::Changed));
        let status = scan(dir, &stop).unwrap();
        assert!(status.initial);
        assert_eq!(status.marks[Path::new("a")], "A");
    }

    #[test]
    fn subproject_partial_results_or_cancelled_request_cannot_commit() {
        let repo = repo();
        let dir = repo.path();
        let sub = dir.join("nested");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("file"), "one").unwrap();
        setup(dir, &["add", "."]);
        let stop = AtomicBool::default();
        assert_eq!(
            CommitPlan::prepare(&scan(&sub, &stop).unwrap()),
            Err(Fault::CommitScope)
        );
        let mut status = scan(dir, &stop).unwrap();
        let plan = CommitPlan::prepare(&status).unwrap();
        status.clipped = true;
        assert_eq!(CommitPlan::prepare(&status), Err(Fault::CommitScope));
        assert!(plan.apply(dir, "test", &AtomicBool::new(true)).is_err());
        assert!(scan(dir, &stop).unwrap().initial);
    }
}
