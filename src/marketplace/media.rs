use super::*;
use gpui::{AppContext, ObjectFit, RenderImage, StyledImage, Task};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct DetailAssets {
    task: Option<Task<()>>,
    image: Option<Arc<RenderImage>>,
    size: Option<u64>,
    error: Option<String>,
}

impl Workspace {
    pub(super) fn market_media(
        &self,
        m: &Manifest,
        installed: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let media = &self.market.assets;
        let ready = media.task.is_none() && !self.plugins.busy;
        let mut actions = row().flex_wrap().gap(px(8.));
        if !m.meta.screenshot.is_empty() {
            let manifest = m.clone();
            let label = if media.image.is_some() {
                self.t("收起截图", "Hide preview")
            } else {
                self.t("查看截图", "View screenshot")
            };
            actions = actions.child(button(
                p.button("market-media", label),
                ready,
                cx,
                move |ui, cx| {
                    if ui.market.assets.image.take().is_none() {
                        ui.market_read_asset(Some(manifest.clone()), cx);
                    }
                },
            ));
        }
        if installed {
            actions = actions
                .child(button(
                    p.button("market-size", self.t("统计数据占用", "Measure storage")),
                    ready,
                    cx,
                    |ui, cx| ui.market_read_asset(None, cx),
                ))
                .when_some(media.size, |d, bytes| {
                    d.child(text(format!("{bytes} B"), 12., p.sub))
                });
        }
        if !ready && media.task.is_some() {
            actions = actions.child(text(self.t("读取中…", "Reading…"), 12., p.muted));
        }
        col()
            .flex_none()
            .gap(px(8.))
            .child(actions)
            .when_some(media.error.as_ref(), |d, e| d.child(message(e, p.red, p)))
            .when_some(media.image.as_ref(), |d, image| {
                d.child(
                    gpui::img(image.clone())
                        .object_fit(ObjectFit::Contain)
                        .w_full()
                        .h(px(270.)),
                )
            })
    }

    fn market_read_asset(&mut self, manifest: Option<Manifest>, cx: &mut Context<Self>) {
        if let Some(m) = &manifest
            && let Some(c) = self
                .plugins
                .catalog
                .as_ref()
                .and_then(|cat| cat.versions(&m.id).find(|c| c.online() && c.manifest == *m))
            && !self.plugins.items.iter().any(|it| it.manifest == *m)
        {
            self.plugin_picture(c.clone(), cx);
            return;
        }
        self.market_read_verified(manifest, cx);
    }

    pub(crate) fn market_show_picture(&mut self, manifest: Manifest, cx: &mut Context<Self>) {
        if self.market.detail.as_ref() == Some(&manifest.id) {
            self.market_read_verified(Some(manifest), cx);
        }
    }
    fn market_read_verified(&mut self, manifest: Option<Manifest>, cx: &mut Context<Self>) {
        let Some(id) = self.market.detail.clone() else {
            return;
        };
        let path = manifest.as_ref().and_then(|m| {
            self.plugins
                .catalog
                .as_ref()?
                .versions(&id)
                .find(|v| {
                    v.manifest == *m
                        && (!v.online() || !self.plugins.items.iter().any(|it| it.manifest == *m))
                })
                .map(|v| v.path.clone())
        });
        self.market.assets.error = None;
        let task = cx.background_spawn(async move {
            if let Some(m) = manifest {
                let frame = image::Frame::new(crate::plugins::screenshot(&m, path.as_deref())?);
                Ok::<_, anyhow::Error>((Some(Arc::new(RenderImage::new([frame]))), None))
            } else {
                Ok((None, Some(crate::plugins::storage_size(&id)?)))
            }
        });
        self.market.assets.task = Some(cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |ui, cx| {
                let media = &mut ui.market.assets;
                media.task = None;
                match result {
                    Ok((image, size)) => {
                        if let Some(image) = image {
                            media.image = Some(image);
                        }
                        if let Some(size) = size {
                            media.size = Some(size);
                        }
                    }
                    Err(e) => media.error = Some(format!("{e:#}")),
                }
                cx.notify();
            });
        }));
    }
}
