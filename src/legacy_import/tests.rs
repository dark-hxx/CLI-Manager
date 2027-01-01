use super::*;
use crate::model::Folder;

pub(super) fn create_fixture(dir: &Path, sql: &str) -> PathBuf {
    let data = dir.join("old-data");
    fs::create_dir_all(&data).unwrap();
    crate::sqlite::execute_batch_for_test(&data.join(DB_FILE), sql).unwrap();
    data
}

pub(super) fn full_schema() -> &'static str {
    "CREATE TABLE groups(id TEXT, name TEXT, parent_id TEXT, sort_order INTEGER, bound_path TEXT);
     CREATE TABLE projects(id TEXT, name TEXT, path TEXT, path_mode TEXT, group_id TEXT,
         group_name TEXT, sort_order INTEGER, cli_tool TEXT, cli_args TEXT, startup_cmd TEXT,
         env_vars TEXT, shell TEXT, environment_type TEXT, ssh_host_id TEXT, remote_path TEXT);
     CREATE TABLE command_templates(id TEXT, project_id TEXT, name TEXT, command TEXT,
         description TEXT, sort_order INTEGER);"
}

#[test]
fn default_directory_matches_legacy_installed_location() {
    let home = Path::new(r"C:\Users\test");
    assert_eq!(
        default_directory_for_home(home),
        Path::new(r"C:\Users\test\.cli-manager")
    );
    assert_eq!(
        default_directory_for_home(Path::new("/home/test")),
        Path::new("/home/test/.cli-manager")
    );
}

#[cfg(windows)]
#[test]
fn wsl_projects_keep_their_distribution() {
    let inside = r"\\wsl.localhost\Debian\srv\app";
    for raw in [
        inside,
        r"\\wsl$\Debian\srv\app",
        r"\\?\UNC\wsl$\Debian\srv\app\",
    ] {
        assert_eq!(normalize_project_path(raw), Some(inside.into()), "{raw}");
    }
    assert_eq!(normalize_project_path(r"\\server\share\app"), None);
    let raw = linux_path(" \"/srv/app\" ").unwrap();
    assert_eq!(
        wsl_project_path(&raw, || Some("Debian".into())),
        Some(inside.into())
    );
    assert_eq!(wsl_project_path(&raw, || None), None);
    assert!(linux_path("//server/share").is_none() && linux_path(r"D:\a").is_none());
    // 导入预览不启动发行版。没有挂载证据时保留为发行版路径。
    assert_eq!(
        wsl_project_path("/mnt/c/Windows", || Some("Unprobed".into())),
        crate::wsl::to_unc("Unprobed", "/mnt/c/Windows")
    );
    crate::wsl::mounts::fixture();
    assert_eq!(
        wsl_project_path("/mnt/c/cli-manager-missing-folder", || Some(
            "Debian".into()
        )),
        None
    );
    assert!(wsl_project_path("/mnt/c/Windows", || Some("Debian".into())).is_some());
}

#[test]
fn preserves_mixed_legacy_order_and_existing_positions() {
    let mut current = Settings::default();
    let existing = current.allocate();
    current.projects.push(Project {
        id: existing,
        name: "当前项目".into(),
        path: PathBuf::from(r"C:\current"),
        parent: None,
        icon: None,
        color: None,
        pinned: false,
        tool: None,
        shell: None,
        ssh: None,
        proxy: Default::default(),
        args: String::new(),
        startup_cmd: String::new(),
        env: String::new(),
        codex: None,
        claude: None,
    });
    current.order.push(existing);
    let folder = FolderKey::Group("folder".into());
    let plan = Plan {
        folders: vec![ImportFolder {
            key: folder.clone(),
            name: "旧目录".into(),
            parent: None,
            icon: None,
            color: None,
            collapsed: false,
            sort: 0,
            row: 0,
        }],
        projects: vec![
            ImportProject {
                old_id: Some("first".into()),
                extra: Default::default(),
                name: "第一".into(),
                path: PathBuf::from(r"C:\first"),
                folder: Some(folder.clone()),
                icon: None,
                color: None,
                pinned: false,
                tool: None,
                shell: None,
                args: String::new(),
                startup_cmd: String::new(),
                env: String::new(),
                sort: 1,
                row: 0,
            },
            ImportProject {
                old_id: Some("second".into()),
                extra: Default::default(),
                name: "第二".into(),
                path: PathBuf::from(r"C:\second"),
                folder: None,
                icon: None,
                color: None,
                pinned: false,
                tool: None,
                shell: None,
                args: String::new(),
                startup_cmd: String::new(),
                env: String::new(),
                sort: 1,
                row: 1,
            },
        ],
        nodes: vec![
            ImportNode::Folder(folder),
            ImportNode::Project(0),
            ImportNode::Project(1),
        ],
        templates: vec![],
        appearance: ImportAppearance::default(),
        skipped: Summary::default(),
        ..Default::default()
    };
    let (merged, summary) = plan.apply(&current, true).unwrap();
    assert_eq!(summary.projects_added, 2);
    assert_eq!(merged.order[0], existing);
    let names: Vec<_> = merged
        .order
        .iter()
        .skip(1)
        .map(|id| {
            merged
                .folder(*id)
                .map(|folder| folder.name.as_str())
                .or_else(|| merged.project(*id).map(|project| project.name.as_str()))
                .unwrap()
        })
        .collect();
    assert_eq!(names, ["旧目录", "第一", "第二"]);
    let (again, second) = plan.apply(&merged, true).unwrap();
    assert_eq!(second.projects_added, 0);
    assert_eq!(second.folders_added, 0);
    assert_eq!(again.order, merged.order);
}

#[test]
fn imports_tree_templates_and_safe_launch_settings_idempotently() {
    let temp = tempfile::tempdir().unwrap();
    let bound = temp.path().join("bound");
    let project = bound.join("repo");
    let existing_path = temp.path().join("existing");
    for path in [&bound, &project, &existing_path] {
        fs::create_dir_all(path).unwrap();
    }
    let escaped = |path: &Path| path.to_string_lossy().replace('\'', "''");
    let sql = format!(
        "{}
         INSERT INTO groups VALUES ('root','工作','',0,'{}'),('child','子组','root',0,'');
         INSERT INTO projects VALUES
           ('p1','继承项目','ignored','inherit','child','',0,'claude','--safe','','{{\"SAFE\":\"yes\",\"PATH\":\"tools;${{env:PATH}}\",\"OPENAI_API_KEY\":\"no\"}}','pwsh','local','',''),
           ('p2','已有项目','{}','custom','', '',0,'codex','--api-key=secret','echo no','{{}}','cmd','local','',''),
           ('p3','远端','','custom','', '',0,'codex','','','{{}}','','ssh','host','/remote');
         INSERT INTO command_templates VALUES
           ('t1','p1','构建','npm run build','',0),('t2','p3','远端命令','x','',1);",
        full_schema(),
        escaped(&bound),
        escaped(&existing_path)
    );
    let data = create_fixture(temp.path(), &sql);
    let before = fs::read(data.join(DB_FILE)).unwrap();
    let mut current = Settings::default();
    let existing_id = current.allocate();
    current.order.push(existing_id);
    current.projects.push(Project {
        id: existing_id,
        name: "已有".into(),
        path: existing_path,
        parent: None,
        icon: None,
        color: None,
        pinned: false,
        tool: Some(Tool::Codex),
        shell: None,
        ssh: None,
        proxy: Default::default(),
        args: String::new(),
        startup_cmd: String::new(),
        env: String::new(),
        codex: None,
        claude: None,
    });

    let plan = load_plan(&data).unwrap();
    let (_, preview) = plan.apply(&current, true).unwrap();
    assert_eq!(preview.folders_added, 2);
    assert_eq!(preview.projects_added, 1);
    assert_eq!(preview.projects_existing, 1);
    assert_eq!(preview.templates_added, 1);
    assert_eq!(preview.skipped_ssh, 1);
    assert_eq!(preview.skipped_templates, 1);
    assert!(preview.skipped_settings >= 3);

    let (merged, summary) = plan.apply(&current, true).unwrap();
    assert_eq!(summary.projects_added, 1);
    let imported = merged
        .projects
        .iter()
        .find(|p| p.name == "继承项目")
        .unwrap();
    assert_eq!(imported.path, bound);
    assert_eq!(imported.tool, Some(Tool::Claude));
    assert_eq!(imported.shell, Some(Tool::Pwsh));
    assert_eq!(imported.args, "--safe");
    assert!(imported.env.contains("SAFE"));
    assert!(imported.env.contains("tools;${env:PATH}"));
    assert!(!imported.env.contains("OPENAI"));
    let parent = merged.folder(imported.parent.unwrap()).unwrap();
    assert_eq!(parent.name, "子组");
    let root = merged.folder(parent.parent.unwrap()).unwrap();
    assert_eq!(root.name, "工作");
    let template = merged.templates.iter().find(|t| t.name == "构建").unwrap();
    assert_eq!(template.project, Some(imported.id));
    assert_eq!(fs::read(data.join(DB_FILE)).unwrap(), before);

    let (again, second) = plan.apply(&merged, true).unwrap();
    assert_eq!(second.projects_added, 0);
    assert_eq!(second.folders_added, 0);
    assert_eq!(second.templates_added, 0);
    assert_eq!(again.projects.len(), merged.projects.len());
    assert_eq!(again.templates.len(), merged.templates.len());
}

#[test]
fn shared_directory_projects_stay_separate_and_recover_missing_path() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("shared");
    fs::create_dir_all(&project).unwrap();
    let dir = project.to_string_lossy().replace('\'', "''");
    let sql = format!(
        "{}
         INSERT INTO projects VALUES
           ('a','energy','{dir}','custom','','',0,'','','','{{\"DEMO\":\"1\",\"PATH\":\"energy-bin\"}}','','local','',''),
           ('b','message','{dir}','custom','','',1,'','','','{{\"PATH\":\"message-bin\"}}','','local','',''),
           ('c','plain','{dir}','custom','','',2,'','','','{{}}','','local','','');",
        full_schema()
    );
    let plan = load_plan(&create_fixture(temp.path(), &sql)).unwrap();
    let (mut merged, first) = plan.apply(&Settings::default(), true).unwrap();
    assert_eq!((first.projects_added, first.paths_restored), (3, 0));

    // 模拟早期导入结果：PATH 已丢失，其中一项又被用户改过。
    merged.projects[0].env = r#"{"DEMO":"edited"}"#.into();
    merged.projects[1].env = r#"{"Path":"mine"}"#.into();
    let (fixed, second) = plan.apply(&merged, true).unwrap();
    assert_eq!((second.projects_added, second.projects_existing), (0, 3));
    assert_eq!(second.paths_restored, 1);
    let env: serde_json::Value = serde_json::from_str(&fixed.projects[0].env).unwrap();
    assert_eq!(
        env,
        serde_json::json!({"DEMO": "edited", "PATH": "energy-bin"})
    );
    assert_eq!(fixed.projects[1].env, r#"{"Path":"mine"}"#);
    assert_eq!(fixed.projects[2].env, merged.projects[2].env);
    assert_eq!(plan.apply(&fixed, true).unwrap().1.paths_restored, 0);

    // 改过名的同目录项目不猜测对应关系。
    merged.projects[0].name = "renamed".into();
    assert_eq!(plan.apply(&merged, true).unwrap().1.paths_restored, 0);
}

#[test]
fn accepts_old_columns_and_synthesizes_group_name_folder() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("legacy");
    fs::create_dir_all(&project).unwrap();
    let sql = format!(
        "CREATE TABLE projects(id TEXT, name TEXT, path TEXT, group_name TEXT,
             sort_order INTEGER, cli_tool TEXT, startup_cmd TEXT, env_vars TEXT);
         INSERT INTO projects VALUES ('p','旧项目','{}','旧分组',0,'','echo ok','{{}}');",
        project.to_string_lossy().replace('\'', "''")
    );
    let data = create_fixture(temp.path(), &sql);
    let plan = load_plan(&data).unwrap();
    let (merged, summary) = plan.apply(&Settings::default(), true).unwrap();
    assert_eq!(summary.projects_added, 1);
    assert_eq!(summary.folders_added, 1);
    assert_eq!(merged.folders[0].name, "旧分组");
    assert_eq!(merged.projects[0].parent, Some(merged.folders[0].id));
    assert_eq!(merged.projects[0].startup_cmd, "echo ok");
}

#[test]
fn maps_known_cli_aliases_and_drops_unsafe_launch_mappings() {
    assert!(matches!(
        mapped_tool("code", ToolKind::Cli),
        Ok((Some(Tool::Codex), false))
    ));
    assert!(matches!(
        mapped_tool("dst.exe", ToolKind::Cli),
        Ok((Some(Tool::DeepSeek), false))
    ));
    assert!(matches!(
        mapped_tool("& \"C:/Program Files/Antigravity/agy.exe\"", ToolKind::Cli),
        Ok((Some(Tool::Agy), false))
    ));
    assert!(matches!(
        mapped_tool("\"C:/Program Files/Claude/claude.cmd\"", ToolKind::Cli),
        Ok((Some(Tool::Claude), false))
    ));
    assert!(matches!(
        mapped_tool("codex --profile custom", ToolKind::Cli),
        Ok((Some(Tool::Codex), true))
    ));
    assert!(mapped_tool("custom-agent", ToolKind::Cli).is_err());
    assert!(matches!(
        mapped_tool("git-bash", ToolKind::Shell),
        Ok((Some(Tool::GitBash), false))
    ));

    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("legacy");
    fs::create_dir_all(&project).unwrap();
    let sql = format!(
        "CREATE TABLE projects(id TEXT, name TEXT, path TEXT, cli_tool TEXT, cli_args TEXT,
             startup_cmd TEXT, env_vars TEXT, shell TEXT);
         INSERT INTO projects VALUES
           ('p','旧项目','{}','custom-agent','--flag','echo unsafe','{{}}','custom-shell');",
        project.to_string_lossy().replace('\'', "''")
    );
    let data = create_fixture(temp.path(), &sql);
    let (merged, summary) = load_plan(&data)
        .unwrap()
        .apply(&Settings::default(), true)
        .unwrap();
    let imported = &merged.projects[0];
    assert!(imported.tool.is_none());
    assert!(imported.shell.is_none());
    assert!(imported.args.is_empty());
    assert!(imported.startup_cmd.is_empty());
    assert!(summary.skipped_settings >= 4);
}

#[test]
fn rejects_bad_paths_and_corrupt_databases() {
    let temp = tempfile::tempdir().unwrap();
    assert!(matches!(load_plan(temp.path()), Err(Issue::Location)));
    let data = temp.path().join("bad");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join(DB_FILE), b"not sqlite").unwrap();
    assert!(matches!(load_plan(&data), Err(Issue::Database)));
}

#[test]
fn reuses_existing_folder_and_keeps_invalid_cycle_as_root() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("repo");
    fs::create_dir_all(&project).unwrap();
    let sql = format!(
        "{}
         INSERT INTO groups VALUES ('a','循环','b',0,''),('b','循环二','a',0,''),('c','根组','',0,'');
         INSERT INTO projects VALUES ('p','项目','{}','custom','b','',0,'','','','{{}}','','local','','');",
        full_schema(),
        project.to_string_lossy().replace('\'', "''")
    );
    let data = create_fixture(temp.path(), &sql);
    let mut current = Settings::default();
    let id = current.allocate();
    current.folders.push(Folder {
        id,
        name: "根组".into(),
        parent: None,
        collapsed: false,
        icon: None,
        color: None,
    });
    current.order.push(id);
    let (merged, summary) = load_plan(&data).unwrap().apply(&current, true).unwrap();
    assert_eq!(summary.folders_existing, 1);
    let imported = merged.projects.iter().find(|p| p.name == "项目").unwrap();
    assert!(merged.folder(imported.parent.unwrap()).is_some());
}

#[test]
fn imports_node_appearance_collapse_pin_and_ui_settings() {
    let temp = tempfile::tempdir().unwrap();
    let repo_a = temp.path().join("repo-a");
    let repo_b = temp.path().join("repo-b");
    fs::create_dir_all(&repo_a).unwrap();
    fs::create_dir_all(&repo_b).unwrap();
    let sql = format!(
        "CREATE TABLE groups(id TEXT, name TEXT, parent_id TEXT, sort_order INTEGER, bound_path TEXT, icon TEXT, color TEXT);
         CREATE TABLE projects(id TEXT, name TEXT, path TEXT, path_mode TEXT, group_id TEXT,
             group_name TEXT, sort_order INTEGER, cli_tool TEXT, cli_args TEXT, startup_cmd TEXT,
             env_vars TEXT, shell TEXT, environment_type TEXT, ssh_host_id TEXT, remote_path TEXT,
             icon TEXT, color TEXT);
         CREATE TABLE command_templates(id TEXT, project_id TEXT, name TEXT, command TEXT,
             description TEXT, sort_order INTEGER);
         INSERT INTO groups VALUES
           ('g1','cnas-agent','',0,'','','p1'),
           ('g2','tavlo','',1,'','🚀','p10');
         INSERT INTO projects VALUES
           ('p1','项目A','{}','custom','g1','',0,'claude','','','{{}}','','local','','','claude-code','#3cb37f'),
           ('p2','项目B','{}','custom','g2','',1,'codex','','','{{}}','','local','','','invalid-icon','bad');",
        repo_a.to_string_lossy().replace('\'', "''"),
        repo_b.to_string_lossy().replace('\'', "''"),
    );
    let data = create_fixture(temp.path(), &sql);
    fs::write(
        data.join(SETTINGS_FILE),
        r#"{
            "collapsedGroupIds": ["g1"],
            "pinnedProjectIds": ["p1"],
            "theme": "light",
            "lightThemePalette": "apple-pure",
            "darkThemePalette": "github-dark",
            "sidebarDensity": "compact",
            "settingsIconStyle": "classic",
            "uiFontSize": 13,
            "uiFontFamily": "\"Microsoft YaHei UI\", \"Segoe UI\", sans-serif",
            "sidebarProjectFilterVisible": true,
            "sidebarWidth": 264
        }"#,
    )
    .unwrap();

    let plan = load_plan(&data).unwrap();
    let (merged, summary) = plan.apply(&Settings::default(), true).unwrap();
    assert!(summary.preferences_imported);
    let g1 = merged
        .folders
        .iter()
        .find(|f| f.name == "cnas-agent")
        .unwrap();
    let g2 = merged.folders.iter().find(|f| f.name == "tavlo").unwrap();
    assert_eq!(g1.color, Some(0xe76860));
    assert!(g1.collapsed);
    assert_eq!(g2.color, Some(0x7c8798));
    assert_eq!(g2.icon.as_deref(), Some("🚀"));
    assert!(!g2.collapsed);

    let p1 = merged.projects.iter().find(|p| p.name == "项目A").unwrap();
    let p2 = merged.projects.iter().find(|p| p.name == "项目B").unwrap();
    assert!(p1.pinned);
    assert_eq!(p1.icon.as_deref(), Some("claude-code"));
    assert_eq!(p1.color, Some(0x3cb37f));
    assert!(!p2.pinned);
    assert_eq!(p2.icon, None);
    assert_eq!(p2.color, None);

    assert!(merged.light);
    assert!(!merged.appearance.general.follow);
    assert_eq!(merged.appearance.general.palettes(), (8, 7));
    assert!(merged.appearance.dense);
    assert!(merged.appearance.general.classic);
    assert_eq!(merged.appearance.general.size, 13);
    assert_eq!(
        merged.appearance.general.face.as_deref(),
        Some("Microsoft YaHei UI")
    );
    assert!(merged.appearance.sidebar.filter);
    assert_eq!(merged.left_width, 264);

    // 选择保留当前偏好后，仍然补入缺少的项目。
    let mut custom = Settings::default();
    custom.appearance.general.size = 15;
    let existing = custom.allocate();
    custom.order.push(existing);
    custom.projects.push(Project {
        id: existing,
        name: "现有".into(),
        path: repo_a.clone(),
        parent: None,
        icon: None,
        color: None,
        pinned: false,
        tool: None,
        shell: None,
        ssh: None,
        proxy: Default::default(),
        args: String::new(),
        startup_cmd: String::new(),
        env: String::new(),
        codex: None,
        claude: None,
    });
    let before_size = custom.appearance.general.size;
    let (merged_non_empty, non_empty_summary) = plan.apply(&custom, false).unwrap();
    assert!(!non_empty_summary.preferences_imported);
    assert_eq!(merged_non_empty.appearance.general.size, before_size);
}

#[test]
fn ignores_corrupt_legacy_settings_json() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let sql = format!(
        "{}
         INSERT INTO projects VALUES ('p1','项目','{}','custom','','',0,'','','','{{}}','','local','','');",
        full_schema(),
        repo.to_string_lossy().replace('\'', "''")
    );
    let data = create_fixture(temp.path(), &sql);
    fs::write(data.join(SETTINGS_FILE), "{ broken json").unwrap();
    let plan = load_plan(&data).unwrap();
    let (merged, summary) = plan.apply(&Settings::default(), true).unwrap();
    assert_eq!(summary.projects_added, 1);
    assert!(!summary.preferences_imported);
    assert!(summary.settings_invalid);
    assert_eq!(merged.projects.len(), 1);
}
