//! Only a separately confirmed restart may activate a staged release.
use super::*;
use deployment::Switch;

impl Operation {
    fn boot_version(&self, client: &Client, version: &str) -> Result<()> {
        let mut startup = Operation {
            root: self.root.clone(),
            env_path: self.env_path.clone(),
            expected: self.expected,
            before: None,
            backup: None,
            live: vec![],
            stop: false,
            recovering: false,
            applied: false,
        };
        startup.invoke_version(None, Some(version))?;
        startup.complete(None, None)?;
        let core =
            discover_at(&self.root).context("启动后找不到内核 / Core not found after startup")?;
        let image = self.root.join("releases").join(version).join(SERVER);
        ensure!(
            core.instance.image == image.canonicalize()?,
            "启动了其他版本 / Unexpected running version"
        );
        self.verify_sessions(&core, client)
    }

    pub(super) fn switch_release(&mut self, c: &Client, plan: Switch) -> Result<()> {
        let roaming = self
            .env_path
            .parent()
            .and_then(Path::parent)
            .context("No configuration")?;
        plan.validate(&self.root)?;
        let back = plan.reverse(&self.root)?;
        let roaming = roaming.to_owned();
        self.stop = true;
        // Recheck PID, creation time, authenticated identity and restartEnds under the lock.
        self.invoke_version(Some(c), Some(&plan.from))?;
        self.complete(Some(c), None)?;
        let result = (|| -> Result<()> {
            {
                let _lock = deploy_lock(&self.root)?;
                plan.apply_locked(&self.root, &roaming)?;
            }
            #[cfg(test)]
            if std::env::var_os("TAP_QA_FAIL_STAGED_START").is_some() {
                bail!("simulated staged start failure");
            }
            self.boot_version(c, &plan.to)
        })();
        if let Err(err) = result {
            // Never kill an uncertain replacement, overwrite another switch or
            // retry a start when there is an unaccounted-for server.pid.
            if discover_at(&self.root).is_some()
                || self.root.join("data/server.pid").try_exists()?
            {
                if back.matches(&self.root).is_ok() {
                    back.remember()?;
                }
                bail!(
                    "切换未确认，检测到运行实例或 PID 记录，未强制停止 / Check running service: {err}"
                );
            }
            {
                let _lock = deploy_lock(&self.root)?;
                if back.matches(&self.root).is_ok() {
                    back.apply_locked(&self.root, &roaming)?;
                }
            }
            self.boot_version(c, &plan.from)
                .context("未能恢复旧服务，请核对当前版本 / Recovery failed")?;
            bail!("切换失败，已恢复原版本和服务 / Previous Core restored: {err}");
        }
        back.remember()
            .context("切换成功，但回退记录未保存 / Switched; rollback record failed")
    }
}
