use crate::{App, Client, View, clean, devices, local};

impl App {
    pub(super) fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }

    pub(super) fn detect(&mut self) -> View {
        self.detected = local::discover();
        let Some(core) = &self.detected else {
            return View::new(
                self.t("连接 Tap Code", "Connect to Tap Code"),
                self.t(
                    "未找到正在运行的本机内核。请先在 Tap Code 启动服务，再点重新检测。\n如果使用远程或自定义安装的内核，请选择手动连接。",
                    "No local Core found. Start the service in Tap Code and check again.\nFor remote or custom installations, connect manually.",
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
                        "确认后将创建有效期为 7 天的 FarDock 设备，允许查看和操作此内核的所有项目和会话。可在 Tap Code 撤销授权。",
                        "Creates a 7-day FarDock device with access to read and control all projects and sessions on this Core. Revoke it in Tap Code.",
                    )
                ),
            )
            .confirm(
                "authorize",
                self.t(
                    "授权 FarDock 访问整个内核（7 天）",
                    "Grant FarDock access to the entire Core for 7 days",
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
                    "{base}\n{}\ntap-code token create --label FarDock --days 7 --plain\n{}",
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

    pub(super) fn connected(&mut self, c: &Client) -> View {
        self.base = None;
        self.detected = None;
        let binding = self.project.and_then(|id| c.bindings.get(&id));
        let hint = if let Some(b) = binding {
            format!(
                "{}  ·  {}\n{}",
                clean(&b.name, 100),
                b.session
                    .as_deref()
                    .unwrap_or(self.t("未选择会话", "No session selected")),
                self.t(
                    "从项目右键菜单新建插件终端，关闭标签只断开连接。",
                    "Right-click the project to start a plugin terminal. Closing the tab only detaches.",
                )
            )
        } else if self.project.is_some() {
            self.t(
                "先绑定当前项目，再从项目右键菜单新建插件终端。已有的本地终端不会转为跨端会话。",
                "Bind the current project, then right-click it to start a plugin terminal. Existing local terminals cannot be shared.",
            )
            .into()
        } else {
            self.t(
                "请选择一个本地项目，再从底栏打开 Tap Code 绑定项目。也可以先配对手机。",
                "Select a local project and open Tap Code from the status bar to bind it, or pair your phone first.",
            )
            .into()
        };
        let mut view = View::new(
            self.t("已连接 Tap Code", "Connected to Tap Code"),
            format!("{}\n{hint}", c.base),
        );
        if binding.is_some() {
            view = view
                .action(
                    "sessions",
                    self.t("会话、历史与审批", "Sessions, history & approvals"),
                )
                .action("project", self.t("项目绑定与配置", "Project settings"));
        } else if self.project.is_some() {
            view = view
                .action("projects", self.t("绑定已有项目", "Bind existing project"))
                .paste(
                    "add",
                    self.t(
                        "粘贴内核上的目录并添加项目",
                        "Paste a directory on the Core host to add a project",
                    ),
                );
        }
        view.action("phone", self.t("手机配对与设备", "Phone pairing & devices"))
            .action("status", self.t("连接详情", "Connection details"))
    }

    pub(super) fn project_settings(&self, c: &Client) -> View {
        let name = self
            .project
            .and_then(|id| c.bindings.get(&id))
            .map_or("未绑定", |b| b.name.as_str());
        View::new(
            self.t("项目设置", "Project settings"),
            format!(
                "{}\n{}",
                clean(name, 100),
                self.t(
                    "新建终端使用内核的账号、配置和 Hook。",
                    "New terminals use the Core account, profiles and hooks."
                )
            ),
        )
        .action("codex", self.t("Codex 启动配置", "Codex profile"))
        .action("claude", self.t("Claude 启动配置", "Claude profile"))
        .action("projects", self.t("切换绑定项目", "Change project"))
        .paste(
            "add",
            self.t(
                "粘贴内核上的目录并添加项目",
                "Paste a directory on the Core host to add a project",
            ),
        )
        .confirm(
            "unbind",
            self.t("解除当前项目绑定", "Unbind current project"),
        )
    }

    pub(super) fn phone(&self, c: &Client) -> View {
        let target = c.mobile.as_deref().unwrap_or(&c.base);
        let view = if let Ok(url) = devices::mobile_address(target) {
            View::new(
                self.t("手机配对与设备", "Phone pairing & devices"),
                format!(
                    "{url}\n{}",
                    self.t(
                        "请确认手机能通过该地址访问同一个内核。生成配对码后，用官方 Tap Code 扫码。",
                        "Check that your phone reaches the same Core here. Scan the pairing code with Tap Code.",
                    )
                ),
            )
            .action(
                "device.pair",
                self.t("生成或查看配对码", "Show pairing code"),
            )
            .paste("mobile", self.t("更换手机连接地址", "Change mobile URL"))
        } else {
            View::new(
                self.t("设置手机连接", "Set up phone access"),
                self.t(
                    "电脑的本机地址不能用于手机。请先为同一个内核配置手机可访问的 HTTPS 地址，支持 WebSocket，再复制地址。\n插件不会开放端口或修改防火墙。",
                    "The local address only works on this PC. Configure an HTTPS URL with WebSocket support that reaches this Core from your phone. The plugin does not open ports or modify firewall settings.",
                ),
            )
            .paste(
                "mobile",
                self.t("粘贴手机可访问的 HTTPS 地址", "Paste HTTPS URL for phone"),
            )
        };
        view.action(
            "device.list",
            self.t("管理已授权设备", "Manage authorized devices"),
        )
    }
}
