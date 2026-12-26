//! User-confirmed package upgrades, shared by local packages and both catalogs.
use super::*;

impl Host {
    pub(super) fn install_candidate(&mut self, candidate: Preview) -> Result<()> {
        self.policy.allow(&candidate)?;
        let id = candidate.id.clone();
        let origin = candidate.origin;
        let running = self.running.get(&id);
        let restart = running.is_some() && !candidate.needs_grant(false);
        if let Some(proc) = running {
            ensure!(
                !proc.in_progress(),
                "插件操作尚未完成，请在面板确认进度 / Finish the active operation first"
            );
            ensure!(
                !proc.has_terminals(),
                "请先断开此插件的终端标签，再更新 / Disconnect plugin terminals before updating"
            );
            self.store.verify_preview(&candidate)?;
            ensure!(
                self.store.load()? == self.registry,
                "插件列表已变化，请刷新 / Registry changed"
            );
            let old = self.registry.find(&id)?;
            self.policy.allow(&old.manifest)?;
            self.store.checked(&old.manifest, old.origin)?;
        }
        let before = running.map(|_| self.registry.clone());
        if before.is_some() {
            self.stop(&id)
                .context("未能停止插件，未替换版本 / Stop failed; package unchanged")?;
        }
        let retired = match self.store.install(&mut self.registry, candidate) {
            Ok(retired) => retired,
            Err(err) => {
                if before.is_some() {
                    self.resume_previous(&id)
                        .with_context(|| format!("更新失败：{err:#}"))?;
                    return Err(err.context("更新失败，已重新启动旧版 / Previous plugin restarted"));
                }
                return Err(err);
            }
        };
        self.failures.remove(&id);
        if restart && let Some(snapshot) = before {
            let activation = self.start(&id).and_then(|()| {
                self.running
                    .get_mut(&id)
                    .context("Missing plugin process")?
                    .ping()
            });
            if let Err(err) = activation {
                self.stop(&id)
                    .context("新版未能停止，请检查插件状态 / Could not stop new plugin")?;
                let rejected = self.registry.find(&id)?.manifest.clone();
                self.store
                    .commit(&mut self.registry, snapshot)
                    .with_context(|| {
                        format!("新版启动失败，自动回退失败 / Rollback failed: {err:#}")
                    })?;
                let restored = self.resume_previous(&id);
                let cleanup = self.store.retire(&rejected, origin);
                restored.with_context(|| format!("新版启动失败 / Activation failed: {err:#}"))?;
                cleanup
                    .context("已恢复旧版，未能清理失败版本 / Restored; failed package retained")?;
                return Err(
                    err.context("新版启动失败，已恢复并启动旧版 / Previous plugin restored")
                );
            }
        }
        if let Some(old) = retired {
            self.store
                .retire(&old, origin)
                .context("已更新，但旧版本文件未能清理 / Updated; previous files retained")?;
        }
        Ok(())
    }

    fn resume_previous(&mut self, id: &str) -> Result<()> {
        self.apply(Action::Start(id.into()), None, true)
            .context("旧版仍在，恢复运行失败 / Previous plugin retained but could not restart")
    }
}
