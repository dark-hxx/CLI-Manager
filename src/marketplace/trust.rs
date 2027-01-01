use super::*;
use crate::plugins::trust::{Change, Origin, fingerprint, parse_key};
use base64::{Engine, engine::general_purpose::STANDARD};

impl Workspace {
    pub(crate) fn plugin_origin(
        &self,
        origin: Origin,
        manifest: &crate::plugins::Manifest,
    ) -> String {
        match origin {
            Origin::UnsignedData if crate::plugins::bundled::embedded(manifest) => {
                self.t("随主程序附带", "Bundled with the app").into()
            }
            Origin::Developer if crate::plugins::bundled::formerly_bundled(manifest) => self
                .t(
                    "以前随主程序附带，可从插件市场更新",
                    "Formerly bundled. Update from the marketplace",
                )
                .into(),
            Origin::Legacy => self.t("旧版安装记录", "Legacy installation").into(),
            Origin::Official => self
                .t("官方签名已验证", "Verified official signature")
                .into(),
            Origin::Community => self
                .t(
                    "社区插件 · 由作者发布，签名已验证",
                    "Community · Published by its author, signature verified",
                )
                .into(),
            Origin::User(key) => format!(
                "{} · {}",
                self.t("本地公钥签名", "Local signature"),
                fingerprint(&key)
            ),
            Origin::Developer => self
                .t("未签名 · 开发者模式", "Unsigned · Developer mode")
                .into(),
            Origin::UnsignedData => self.t("未签名 · 仅数据", "Unsigned · Data only").into(),
        }
    }

    /// 官方或社区。本地安装的包两者都不是。
    pub(super) fn plugin_publisher(&self, id: &str, origin: Origin) -> Option<&'static str> {
        match origin {
            Origin::Official => Some(self.t("官方", "Official")),
            Origin::Community => Some(self.t("社区", "Community")),
            Origin::UnsignedData if crate::plugins::bundled::includes(id) => {
                Some(self.t("官方", "Official"))
            }
            _ => None,
        }
    }

    pub(super) fn plugin_trust(&self, p: Theme, cx: &Context<Self>) -> Div {
        let trust = &self.plugins.trust;
        let idle = !self.plugins.busy && self.workspace_writable();
        let title = |s: &'static str| text(s, 14., p.text).font_weight(FontWeight::SEMIBOLD);
        let scope = self.t(
            "开发者模式只适用于本地安装。自定义市场可单独选择已信任的公钥，在线目录和插件包仍须验签。",
            "Developer mode applies only to local installs. Custom markets can use a selected trusted key. Online catalogs and packages must be signed.",
        );
        let mut body = col()
            .gap(px(12.))
            .flex_none()
            .min_w_0()
            .child(title(self.t("开发者与信任", "Developer & trust")))
            .child(text(scope, 12., p.sub));
        if let Some(change) = self.market.pending_trust {
            let (label, warning) = match change {
                Change::Developer(true) => (
                    self.t("开启开发者模式","Enable developer mode"),
                    self.t(
                        "仅用于测试自己构建的未签名原生包。插件启动后可用你的权限访问文件和网络。已签名的包仍须验签。",
                        "Only test unsigned native packages you built yourself. They can access files and the network as you. Signed packages still require verification.",
                    ),
                ),
                Change::Developer(false) => (
                    self.t("关闭开发者模式","Disable developer mode"),
                    self.t(
                        "将停止并禁用自行安装的未签名原生插件，保留插件和数据。以前随主程序附带的不受影响。",
                        "Unsigned native plugins you installed will stop and be disabled. Packages and data are retained. Formerly bundled plugins are not affected.",
                    ),
                ),
                Change::Add(_) => (
                    self.t("信任此公钥","Trust this key"),
                    self.t(
                        "请通过独立渠道向作者核对指纹。信任此公钥签名的本地插件（包括原生程序）后，也可在自定义市场中选择该公钥。",
                        "Verify the fingerprint independently. This trusts local packages signed by this key, including native code with your privileges. The key also becomes selectable for custom markets.",
                    ),
                ),
                Change::Remove(_) => (
                    self.t("移除信任","Remove trust"),
                    self.t(
                        "将停止并禁用此公钥签名的插件，保留插件和数据。使用此公钥的市场将无法同步。",
                        "Plugins signed with this key will stop and be disabled. Packages and data are retained. Markets using this key will no longer sync.",
                    ),
                ),
            };
            let mut review = card(p).p(px(16.)).gap(px(12.)).child(title(label));
            if let Change::Add(key) | Change::Remove(key) = change {
                review = review.child(text(fingerprint(&key), 13., p.accent)).child(
                    text(STANDARD.encode(key), 12., p.sub)
                        .truncate()
                        .id("review-key")
                        .tooltip(p.tip(STANDARD.encode(key))),
                );
            }
            return body.child(
                review.child(message(warning, p.red, p)).child(
                    row()
                        .flex_wrap()
                        .gap(px(8.))
                        .justify_end()
                        .child(button(
                            p.button("trust-cancel", self.t("取消", "Cancel")),
                            true,
                            cx,
                            |ui, _| ui.market.pending_trust = None,
                        ))
                        .child(button(
                            p.primary("trust-confirm").child(label),
                            idle,
                            cx,
                            move |ui, cx| {
                                ui.market.pending_trust = None;
                                ui.plugin_action(Action::Trust(change), cx);
                            },
                        )),
                ),
            );
        }
        let dev = trust.developer;
        let toggle = button(
            self.switch_view("plugin-developer".to_string(), dev, p),
            idle,
            cx,
            move |ui, _| ui.review_trust(Change::Developer(!dev)),
        );
        let hint = self.t(
            "允许本地安装未签名的原生插件。默认关闭，测试完成后建议关闭。",
            "Allow unsigned local native plugins. Off by default. Turn off after testing.",
        );
        let warning = self.t(
            "已开启 · 原生插件不受沙箱保护，仅安装你信任的代码。",
            "Enabled · Native plugins are not sandboxed. Install only code you trust.",
        );
        body = body.child(
            card(p)
                .p(px(16.))
                .gap(px(8.))
                .child(
                    row()
                        .gap(px(10.))
                        .child(
                            title(self.t("开发者模式", "Developer mode"))
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(toggle),
                )
                .child(text(hint, 12., p.sub))
                .when(dev, |d| d.child(message(warning, p.red, p))),
        );
        let paste = button(
            p.button("plugin-paste-key", self.t("粘贴公钥", "Paste public key")),
            idle && trust.keys.len() < 16,
            cx,
            |ui, cx| {
                let value = cx
                    .read_from_clipboard()
                    .and_then(|i| i.text())
                    .unwrap_or_default();
                match parse_key(&value) {
                    Ok(key) => ui.review_trust(Change::Add(key)),
                    Err(e) => ui.plugins.error = Some(e.to_string()),
                }
            },
        );
        let help = self.t(
            "从剪贴板导入作者的 Ed25519 公钥（Base64），最多 16 个。不要粘贴私钥。",
            "Paste an author's Base64 Ed25519 public key (up to 16). Never paste a private key.",
        );
        let mut keys = card(p)
            .p(px(16.))
            .gap(px(10.))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .justify_between()
                    .child(title(self.t("信任的公钥", "Trusted keys")))
                    .child(paste),
            )
            .child(text(help, 12., p.sub));
        if trust.keys.is_empty() {
            keys = keys.child(text(
                self.t("尚未添加本地公钥", "No local keys added"),
                12.,
                p.muted,
            ));
        }
        for (i, &key) in trust.keys.iter().enumerate() {
            let encoded = STANDARD.encode(key);
            keys = keys.child(
                row()
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .pt(px(10.))
                    .gap(px(6.))
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .gap(px(4.))
                            .child(
                                text(fingerprint(&key), 12., p.text)
                                    .truncate()
                                    .id(("key-id", i))
                                    .tooltip(p.tip(fingerprint(&key))),
                            )
                            .child(
                                text(encoded.clone(), 12., p.muted)
                                    .truncate()
                                    .id(("key-value", i))
                                    .tooltip(p.tip(encoded.clone())),
                            ),
                    )
                    .child(button(
                        p.icon_button(("key-copy", i), COPY)
                            .tooltip(p.tip(self.t("复制公钥", "Copy public key"))),
                        true,
                        cx,
                        move |ui, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(encoded.clone()));
                            ui.show(ui.t("公钥已复制", "Public key copied"), cx);
                        },
                    ))
                    .child(button(
                        p.button(("key-remove", i), self.t("移除", "Remove")),
                        idle,
                        cx,
                        move |ui, _| ui.review_trust(Change::Remove(key)),
                    )),
            );
        }
        body.child(keys)
    }

    fn review_trust(&mut self, change: Change) {
        self.plugins.error = None;
        self.market.pending_trust = Some(change);
        self.market.detail_scroll = ScrollHandle::default();
    }
}
