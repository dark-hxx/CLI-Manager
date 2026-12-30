use crate::{App, Client, View, clean, local};

impl App {
    pub(super) fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }

    pub(super) fn connection_problem(&mut self, c: &Client, err: anyhow::Error) -> View {
        use crate::core::ConnectionIssue;
        self.detected = None;
        self.base = Some(c.base.clone());
        let issue = err.downcast_ref::<ConnectionIssue>();
        let offline = matches!(issue, Some(ConnectionIssue::Refused))
            && c.base.starts_with("http://127.0.0.1:")
            && local::discover().is_none();
        let title = match issue {
            Some(ConnectionIssue::Unauthorized) => self.t("需要重新授权", "Authorization required"),
            Some(ConnectionIssue::Timeout) => self.t("内核响应超时", "Core timed out"),
            _ if offline => self.t("本机内核未在此端口运行", "No local Core on this port"),
            _ => self.t("无法连接 Tap Code", "Cannot connect to Tap Code"),
        };
        let body = if offline {
            format!("{}\n{}", c.base, self.t(
                "核对监听网卡并启动内核。已保留项目绑定，无需清除配置。",
                "Check the adapter and start Core. Project bindings are retained; no reset needed."
            ))
        } else {
            format!(
                "{}\n{}\n{}",
                c.base,
                clean(&err.to_string(), 162),
                self.t(
                    "已保留项目绑定，无需清除配置。",
                    "Bindings retained. No reset needed."
                )
            )
        };
        View::new(title, body)
            .action("home", self.t("重试连接", "Retry"))
            .action("detect", self.t("重新检测", "Detect Core"))
            .action("manual", self.t("使用设备令牌连接", "Use a device token"))
            .confirm(
                "logout",
                self.t(
                    "清除本机连接与项目绑定",
                    "Forget local connection and bindings",
                ),
            )
    }

    pub(super) fn detect(&mut self) -> View {
        self.detected = local::discover();
        let Some(core) = &self.detected else {
            return View::new(
                self.t("连接 Tap Code", "Connect to Tap Code"),
                self.t(
                    "未找到正在运行的本机内核。可启动受管版本，或在官方工具启动后重新检测。\n如果使用远程或自定义安装的内核，请选择手动连接。",
                    "No local Core found. Start the managed version or use the official tool and retry.\nFor remote or custom installations, connect manually.",
                ),
            )
            .action("detect", self.t("重新检测", "Check again"))
            .action("manual", self.t("手动连接", "Connect manually"));
        };
        self.base = Some(core.base.clone());
        let view = if core.can_authorize() {
            View::new(
                self.t("已发现本机内核", "Local Core detected"),
                format!(
                    "{}\n{}",
                    core.base,
                    self.t(
                        "确认后将创建有效期为 7 天的 CLI-Manager 设备，允许查看和操作此内核的所有项目和会话。可在 Tap Code 撤销授权。",
                        "Creates a 7-day CLI-Manager device with access to read and control all projects and sessions on this Core. Revoke it in Tap Code.",
                    )
                ),
            )
            .confirm(
                "authorize",
                self.t(
                    "授权 CLI-Manager 访问整个内核（7 天）",
                    "Grant CLI-Manager access to the entire Core for 7 days",
                ),
            )
        } else {
            View::new(
                self.t("已发现本机内核", "Local Core detected"),
                format!(
                    "{}\n{}",
                    core.base,
                    self.t(
                        "此版本请使用设备令牌连接，已为你填好地址。",
                        "Use a device token for this version. The address has been filled in."
                    )
                ),
            )
        };
        view.action(
            "manual",
            self.t(
                "使用设备令牌或连接其他内核",
                "Use a token or connect to another Core",
            ),
        )
        .action("detect", self.t("重新检测", "Check again"))
    }

    pub(super) fn manual(&mut self) -> View {
        self.detected = None;
        let view = if let Some(base) = &self.base {
            View::new(
                self.t("使用设备令牌连接", "Connect with a device token"),
                format!(
                    "{base}\n{}\ntap-code token create --label CLI-Manager --days 7 --plain\n{}",
                    self.t(
                        "在内核主机用官方工具创建设备令牌，或运行：",
                        "Create a device token on the Core host, or run:"
                    ),
                    self.t(
                        "仅复制令牌本身，用后清空剪贴板。不要使用供应商密钥。",
                        "Copy only the device token, not an API key. Clear the clipboard afterwards.",
                    )
                ),
            )
            .paste(
                "token",
                &format!(
                    "{} {}",
                    self.t("将设备令牌发送至", "Send device token to"),
                    clean(base, 92)
                ),
            )
            .paste("base", self.t("更换内核地址", "Change Core address"))
        } else {
            View::new(
                self.t("手动连接", "Connect manually"),
                self.t(
                    "请复制内核的完整根地址。远程内核使用 HTTPS，本机可使用官方工具显示的本地地址。\n粘贴地址后再提供设备令牌。",
                    "Copy the Core root URL. Use HTTPS for remote access or the local address shown in Tap Code. Paste the URL first, then a device token.",
                ),
            )
            .paste("base", self.t("粘贴内核地址", "Paste Core URL"))
        };
        view.action("detect", self.t("检测本机内核", "Find local Core"))
    }
}
