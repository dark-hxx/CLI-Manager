//! Stage while the service is running. Selection is separate from activation.
use super::*;

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Switch {
    pub from: String,
    pub to: String,
    digest: String,
}

fn archive(root: &Path, v: &str) -> Result<String> {
    ensure!(valid_version(v), UNVERIFIED);
    match v {
        CURRENT => Ok(release::SHA256.into()),
        LOCAL_BUILD => Ok(LOCAL_IMAGE.into()),
        PREVIOUS => bail!(UNVERIFIED),
        _ => receipt::archive(&root.join("releases").join(v), v),
    }
}

impl Switch {
    pub(crate) fn new(from: &str, to: &str, digest: &str) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            digest: digest.into(),
        }
    }

    pub(crate) fn ready(&self) -> bool {
        let Some(root) = known_folder(&FOLDERID_LocalAppData).map(|p| p.join(INSTANCE)) else {
            return false;
        };
        self.matches(&root).is_ok()
    }

    pub(crate) fn matches(&self, root: &Path) -> Result<()> {
        ensure!(
            valid_version(&self.from)
                && valid_version(&self.to)
                && !self.from.eq_ignore_ascii_case(&self.to)
                && version(root)?.as_deref() == Some(&self.from)
                && archive(root, &self.to)? == self.digest,
            UNVERIFIED
        );
        Ok(())
    }

    pub(crate) fn validate(&self, root: &Path) -> Result<()> {
        directory(root)?;
        directory(&root.join("releases"))?;
        validate_marker(root, INSTANCE)?;
        self.matches(root)?;
        let active = root.join("releases").join(&self.from);
        let target = root.join("releases").join(&self.to);
        ensure!(
            root.join("current").symlink_metadata()?.file_attributes()
                & FILE_ATTRIBUTE_REPARSE_POINT
                != 0
                && root.join("current").canonicalize()? == active.canonicalize()?,
            UNVERIFIED
        );
        no_links(&target)?;
        verified(&active, &self.from)?;
        verified(&target, &self.to)?;
        Ok(())
    }

    pub(crate) fn reverse(&self, root: &Path) -> Result<Self> {
        Ok(Self::new(&self.to, &self.from, &archive(root, &self.from)?))
    }

    // Caller owns the deployment lock. Never change a pointer under a running service.
    pub(crate) fn apply_locked(&self, root: &Path, roaming: &Path) -> Result<()> {
        self.validate(root)?;
        require_stopped(root)?;
        let local = root.parent().context(UNVERIFIED)?;
        let temp = tempfile::tempdir_in(local)?;
        switch_pointer(local, roaming, root, temp.path(), true, &self.to)
    }

    pub(crate) fn apply_offline(&self) -> Result<()> {
        let root = known_folder(&FOLDERID_LocalAppData)
            .context(UNVERIFIED)?
            .join(INSTANCE);
        let roaming = known_folder(&FOLDERID_RoamingAppData).context(UNVERIFIED)?;
        ensure!(
            super::super::discover().is_none(),
            "请先停止内核 / Stop Core first"
        );
        let _dir = directory(&root)?;
        let _lock = deploy_lock(&root)?;
        let reverse = self.reverse(&root)?;
        self.apply_locked(&root, &roaming)?;
        Self::forget_stage();
        reverse.remember()
    }

    pub(crate) fn remember(&self) -> Result<()> {
        self.record("core-previous.json")
    }

    fn record(&self, file: &str) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(".")?;
        serde_json::to_writer(&mut tmp, self)?;
        tmp.persist(file)?;
        Ok(())
    }

    fn read(file: &str) -> Option<Self> {
        let f = locked(Path::new(file), 2048).ok()?;
        let plan: Self = serde_json::from_reader(f).ok()?;
        plan.ready().then_some(plan)
    }

    pub(crate) fn previous() -> Option<Self> {
        Self::read("core-previous.json")
    }

    pub(crate) fn staged() -> Option<Self> {
        Self::read("core-staged.json")
    }

    pub(crate) fn forget_stage() {
        // Only our own marker; retained, verified binaries may still be used by holders.
        let _ = fs::remove_file("core-staged.json");
    }
}

pub(super) fn stage(local: &Path, from: &str, file: File, source: &Source) -> Result<()> {
    source.validate()?;
    let root = local.join(INSTANCE);
    let _dirs = [directory(&root)?, directory(&root.join("releases"))?];
    validate_marker(&root, INSTANCE)?;
    let plan = Switch::new(from, &source.version, source.hash());
    let tmp = tempfile::tempdir_in(local)?;
    release::extract(file, tmp.path(), source.hash())?;
    let extracted = tmp.path().join("tap-code");
    verify_metadata(&extracted, &source.version)?;
    if source.version != CURRENT {
        receipt::register(&extracted, source)?;
    }
    verified(&extracted, &source.version)?;
    let _lock = deploy_lock(&root)?;
    ensure!(
        version(&root)?.as_deref() == Some(from) && !from.eq_ignore_ascii_case(&source.version),
        UNVERIFIED
    );
    let target = root.join("releases").join(&source.version);
    if !exists(&target)? {
        fs::rename(&extracted, &target)?;
    }
    plan.validate(&root)?;
    plan.record("core-staged.json")
}
