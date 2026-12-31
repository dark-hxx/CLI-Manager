use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::git) enum Action {
    Stage,
    Unstage,
    /// 用暂存区的内容恢复文件，只对远程项目提供。
    Discard,
}

#[derive(Clone, Debug)]
pub(in crate::git) struct IndexEdit {
    pub action: Action,
    pub change: Change,
    pub partial: bool,
    pub(super) head: String,
    pub(super) branch: String,
    pub(super) record: String,
    pub(super) checked_at: Checked,
}

impl IndexEdit {
    pub(in crate::git) fn prepare(snapshot: &Snapshot, change: &Change) -> Result<Self> {
        let path = &change.path;
        if !valid_path(path)
            || path.to_string_lossy().chars().any(char::is_control)
            || !matches!(change.mark, "?" | "A" | "D" | "M")
        {
            return Err(Fault::InvalidPath);
        }
        let mut found = false;
        let mut partial = false;
        for item in &snapshot.items {
            if let Item::File(file) = item
                && file.path == *path
            {
                found |= file == change;
                partial |= file.group != change.group;
            }
        }
        if !found || !(snapshot.initial || valid_hash(&snapshot.head)) {
            return Err(Fault::Changed);
        }
        let record = snapshot.records.get(path).ok_or(Fault::Changed)?;
        for entry in record.split_terminator('\0') {
            // Reject symlinks and gitlinks even for a deletion (no filesystem entry left).
            if !entry.starts_with("? ")
                && (!entry.starts_with("1 ")
                    || entry
                        .split(' ')
                        .skip(3)
                        .take(3)
                        .any(|mode| !matches!(mode, "000000" | "100644" | "100755")))
            {
                return Err(Fault::InvalidPath);
            }
        }
        Ok(Self {
            action: if change.group == Group::Staged {
                Action::Unstage
            } else {
                Action::Stage
            },
            change: change.clone(),
            partial,
            head: snapshot.head.clone(),
            branch: snapshot.branch.clone(),
            record: record.clone(),
            checked_at: snapshot.checked_at.clone().ok_or(Fault::Changed)?,
        })
    }

    /// 未跟踪的文件没有别的副本，不能放弃。
    pub(in crate::git) fn discard(snapshot: &Snapshot, change: &Change) -> Result<Self> {
        if change.group != Group::Working || !matches!(change.mark, "M" | "D") {
            return Err(Fault::InvalidPath);
        }
        let mut edit = Self::prepare(snapshot, change)?;
        edit.action = Action::Discard;
        Ok(edit)
    }

    fn check_file(&self, dir: &Path) -> Result<()> {
        let Checked::Local(checked_at) = self.checked_at else {
            return Err(Fault::InvalidPath);
        };
        if let Some(place) = wsl::place(dir) {
            return match wsl::modified(&place, &self.change.path)? {
                Some(time) if time > checked_at => Err(Fault::Changed),
                None if self.change.mark != "D" || self.partial => Err(Fault::Changed),
                _ => Ok(()),
            };
        }
        let mut file = dir.to_owned();
        let target = dir.join(&self.change.path);
        let mut exists = false;
        for component in self.change.path.components() {
            file.push(component);
            match fs::symlink_metadata(&file) {
                Ok(meta) if crate::files::is_link(&meta) => return Err(Fault::InvalidPath),
                Ok(meta) if file == target => {
                    if !meta.is_file() {
                        return Err(Fault::InvalidPath);
                    }
                    if meta.modified().map_err(|_| Fault::Changed)? > checked_at {
                        return Err(Fault::Changed);
                    }
                    exists = true;
                }
                Ok(meta) if meta.is_dir() => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                _ => return Err(Fault::InvalidPath),
            }
        }
        // Do not discard the only copy of a staged addition after it vanished from disk.
        if !exists && (self.change.mark != "D" || self.partial) {
            return Err(Fault::Changed);
        }
        Ok(())
    }

    pub(in crate::git) fn apply(&self, dir: &Path, stop: &AtomicBool) -> Result<()> {
        if let Some(place) = Place::parse(dir) {
            return remote::edit(&place, self, stop);
        }
        if self.action == Action::Discard {
            return Err(Fault::InvalidPath);
        }
        self.check_file(dir)?;
        let path = &self.change.path;
        let current = scan_path(dir, path, stop)?;
        if current.clipped
            || current.head != self.head
            || current.branch != self.branch
            || current.records.len() != 1
            || current.records.get(path) != Some(&self.record)
        {
            return Err(Fault::Changed);
        }
        self.check_file(dir)?;
        let mut cmd = git(dir)?;
        if self.change.group != Group::Staged {
            // Unlike "git add", update-index never stages a whole directory recursively.
            cmd.args(["update-index", "--add", "--remove", "--"]);
        } else if current.initial {
            // No HEAD to restore from. Never force removal of unmatched staged content.
            cmd.args(["rm", "--cached", "--quiet", "--"]);
        } else {
            cmd.args(["restore", "--staged", "--source", &self.head, "--"]);
        }
        if stop.load(Ordering::Relaxed) {
            return Err(Fault::Changed);
        }
        // Git owns index.lock. Switching projects cancels preparation, not a write that
        // has already begun. The normal command timeout and output cap remain in force.
        let output = run(cmd.arg(wsl::argument(dir, path)), &AtomicBool::new(false))?;
        if output.code != Some(0) || output.clipped {
            return Err(Fault::IndexUpdate);
        }
        Ok(())
    }
}
