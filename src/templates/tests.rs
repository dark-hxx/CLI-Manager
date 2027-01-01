use super::*;

fn entry(command: &str) -> Template {
    Template {
        id: 1,
        project: None,
        name: "Build".into(),
        command: command.into(),
        description: "前端服务".into(),
        category: String::new(),
        pinned: false,
        tags: Vec::new(),
        use_count: 0,
        last_used_at: None,
    }
}

#[test]
fn scope_search_and_expansion_are_project_specific_and_one_pass() {
    let mut settings = Settings::default();
    let id = settings.select(r"C:\代码 工作区".into());
    settings.project_mut(id).unwrap().name = "服务-${projectPath}".into();
    let mut t = entry(r#"echo "${projectName}" $HOME "${projectPath}" $?"#);
    t.category = "部署".into();
    assert!(t.matches("build", &settings));
    assert!(t.matches("前端", &settings));
    assert!(t.matches("部署", &settings));
    assert!(t.matches("home", &settings));
    assert!(t.expand(None, settings.lang).is_err());
    t.project = Some(id);
    assert!(!t.visible_to(Some(id + 1)));
    assert!(!t.visible_to(None));
    assert_eq!(
        t.expand(settings.project(id), settings.lang).unwrap(),
        r#"echo "服务-${projectPath}" $HOME "C:\代码 工作区" $?"#
    );
    let other = settings.select(r"C:\other".into());
    assert!(t.expand(settings.project(other), settings.lang).is_err());
    assert_eq!(
        entry("git status").expand(None, settings.lang).unwrap(),
        "git status"
    );
}

#[test]
fn command_controls_are_rejected_before_and_after_substitution() {
    let mut settings = Settings::default();
    let id = settings.select(r"C:\demo".into());
    assert!(entry("echo line1\necho line2\t# ok").valid());
    assert_eq!(
        entry("echo line1\necho line2")
            .expand(None, settings.lang)
            .unwrap(),
        "echo line1\necho line2"
    );
    for command in [
        " ",
        "echo\r",
        "a\u{1b}b",
        "x\u{85}",
        "x\u{2028}",
        "x\u{2029}",
    ] {
        assert!(!entry(command).valid());
        assert!(entry(command).expand(None, settings.lang).is_err());
    }
    let mut form = Templates::default();
    form.insert(Field::Command, "git status", settings.lang);
    form.insert(Field::Command, "a\u{1b}b", settings.lang);
    assert!(form.error.is_some());
    assert_eq!(form.value(Field::Command), "git status");
    settings.project_mut(id).unwrap().name = "example\r".to_owned();
    let t = entry("echo ${projectName}");
    assert!(t.expand(settings.project(id), settings.lang).is_err());
    settings.project_mut(id).unwrap().name = "example\n".to_owned();
    assert!(t.expand(settings.project(id), settings.lang).is_err());
    settings.project_mut(id).unwrap().name = "x".repeat(32 * 1024);
    assert!(t.expand(settings.project(id), settings.lang).is_err());
}

#[test]
fn legacy_blank_global_template_loads_but_requires_command_to_save_or_run() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("workspace.json");
    let mut prefs = Settings::default();
    let project = prefs.select(tmp.path().join("demo"));
    let legacy_id = prefs.allocate();
    prefs.templates.push(Template {
        id: legacy_id,
        project: None,
        name: "Build".into(),
        command: String::new(),
        description: "echo 备注".into(),
        category: String::new(),
        pinned: false,
        tags: Vec::new(),
        use_count: 0,
        last_used_at: None,
    });
    prefs.save(&file)?;

    let mut prefs = Settings::load(&file)?;
    let saved = &prefs.templates[0];
    assert!(saved.valid());
    assert!(!saved.saveable());
    assert!(saved.preview(&prefs).is_err());
    assert!(saved.expand(prefs.project(project), prefs.lang).is_err());

    let mut form = Templates::default();
    form.insert(Field::Name, "build", prefs.lang);
    assert!(form.save_to(&mut prefs, None).is_err());

    let key = Key::Saved(legacy_id);
    form.select(Some(key), &prefs);
    assert!(form.show_description);
    assert!(form.save_to(&mut prefs, None).is_err());
    form.insert(Field::Command, "echo command", prefs.lang);
    form.save_to(&mut prefs, None).unwrap();
    assert_eq!(form.id, Some(key));
    assert_eq!(prefs.templates.len(), 1);
    assert_eq!(
        form.saved(&prefs).unwrap().preview(&prefs).unwrap(),
        "echo command"
    );
    form.command_code.buffer.select_all();
    form.command_code.insert("");
    assert!(form.save_to(&mut prefs, None).is_err());
    assert!(form.delete(key, &mut prefs));
    assert!(prefs.templates.is_empty());
    Ok(())
}

#[test]
fn all_scopes_require_commands_on_save_while_only_legacy_global_loads_empty() {
    let mut prefs = Settings::default();
    let project = prefs.select("demo".into());
    let mut form = Templates::default();
    assert!(form.save_to(&mut prefs, None).is_err());
    form.insert(Field::Name, "Name", prefs.lang);
    for scope in [
        Scope::Global,
        Scope::Project(None),
        Scope::Project(Some(project)),
        Scope::Session { tab: 99, project },
    ] {
        form.change_scope(scope);
        assert!(form.save_to(&mut prefs, Some(99)).is_err());
    }
    assert!(prefs.templates.is_empty());
    assert!(form.local.items.is_empty());
    let mut blank = entry("");
    assert!(blank.valid());
    assert!(!blank.saveable());
    blank.project = Some(project);
    assert!(!blank.valid());
    blank.project = None;
    blank.description = "not\nsingle line".into();
    assert!(!blank.valid());
}

#[test]
fn template_scope_filter_separates_session_from_project_and_keeps_visible_saves() {
    let mut prefs = Settings::default();
    let project = prefs.select("demo".into());
    let mut form = Templates::default();
    for scope in [
        Scope::Global,
        Scope::Project(Some(project)),
        Scope::Session { tab: 9, project },
    ] {
        form.select(None, &prefs);
        form.change_scope(scope);
        form.insert(Field::Name, "Build", prefs.lang);
        form.insert(Field::Command, "test", prefs.lang);
        form.save_to(&mut prefs, Some(9)).unwrap();
    }
    for (filter, n) in [
        (Filter::All, 3),
        (Filter::Global, 1),
        (Filter::Project, 1),
        (Filter::Session, 1),
    ] {
        assert_eq!(
            form.entries(&prefs, Some(9))
                .filter(|(k, item)| filter.includes(*k, item))
                .count(),
            n
        );
    }
    form.filter = Filter::Global;
    form.category_tab = CategoryTab::Category("Git".into());
    form.select(Some(Key::Saved(prefs.templates[0].id)), &prefs);
    assert!(form.filter == Filter::Global);
    form.save_to(&mut prefs, Some(9)).unwrap();
    assert!(form.filter == Filter::Global);
    assert_eq!(form.category_tab, CategoryTab::All);

    form.category_tab = CategoryTab::Frequent;
    form.save_to(&mut prefs, Some(9)).unwrap();
    assert_eq!(form.category_tab, CategoryTab::All);

    form.filter = Filter::Project;
    form.save_to(&mut prefs, Some(9)).unwrap();
    assert!(form.filter == Filter::All);

    form.focus(Some(Field::Search));
    form.search_cursor = form.id;
    form.insert(Field::Search, "build", prefs.lang);
    assert!(form.search_cursor.is_none());
    assert_eq!(form.value(Field::Name), "Build");
    assert!(!form.dirty(&prefs));
}

#[test]
fn explicit_scope_previews_and_reloads_without_switching_active_project() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("workspace.json");
    let mut prefs = Settings::default();
    let scoped = prefs.select(dir.path().join("target"));
    let other = prefs.select(dir.path().join("active"));
    prefs.project_mut(scoped).unwrap().name = "目标项目".into();
    let mut form = Templates::default();
    form.select(None, &prefs);
    form.insert(Field::Name, "Local", prefs.lang);
    form.insert(Field::Command, "echo ${projectName}", prefs.lang);
    form.change_scope(Scope::Project(Some(scoped)));
    assert_eq!(form.draft().preview(&prefs).unwrap(), "echo 目标项目");
    form.save_to(&mut prefs, None).unwrap();
    let id = form.id.unwrap();
    let saved = form.saved(&prefs).unwrap();
    assert!(saved.matches("目标项目", &prefs));
    assert!(saved.expand(prefs.project(other), prefs.lang).is_err());
    assert!(!form.accepts_shell(Some(other), other, Tool::Cmd));
    assert_eq!(prefs.last, Some(other));
    prefs.save(&file)?;
    let mut prefs = Settings::load(&file)?;
    form.blur();
    form.select(Some(id), &prefs);
    assert_eq!(prefs.last, Some(other));
    assert_eq!(form.scope.project(), Some(scoped));
    assert_eq!(form.draft().preview(&prefs).unwrap(), "echo 目标项目");
    form.change_scope(Scope::Project(Some(other)));
    form.save_to(&mut prefs, None).unwrap();
    assert_eq!(prefs.templates.len(), 1);
    assert_eq!(prefs.templates[0].project, Some(scoped));
    form.shell = Some(99);
    form.save_to(&mut prefs, None).unwrap();
    assert_eq!(form.shell, Some(99));
    form.change_scope(Scope::Project(Some(scoped)));
    prefs.remove(scoped);
    assert!(form.draft().preview(&prefs).is_err());
    assert!(form.save_to(&mut prefs, None).is_err());
    assert!(prefs.templates.is_empty());
    Ok(())
}

#[test]
fn shell_targets_are_local_project_only_and_ephemeral() {
    let mut form = Templates::default();
    assert!(!form.accepts_shell(None, 1, Tool::Cmd));
    assert!(!form.accepts_shell(Some(1), 2, Tool::Cmd));
    assert!(!form.accepts_shell(Some(1), 1, Tool::Codex));
    assert!(form.accepts_shell(Some(1), 1, Tool::PowerShell));
    assert!(form.accepts_shell(Some(1), 1, Tool::CustomShell(7)));
    assert!(!form.accepts_shell(Some(1), 2, Tool::CustomShell(7)));
    form.shell = Some(22);
    assert_eq!(form.shell, Some(22));
    form.change_scope(Scope::Project(Some(2)));
    assert_eq!(form.shell, None);
    assert!(!form.accepts_shell(Some(1), 1, Tool::PowerShell));
    assert!(!form.accepts_shell(Some(1), 2, Tool::PowerShell));
    assert!(form.accepts_shell(Some(2), 2, Tool::PowerShell));
    form.shell = Some(23);
    form.blur();
    assert_eq!(form.shell, None);
}

#[test]
fn scoped_edits_and_deletes_recheck_identity_across_reload() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("workspace.json");
    let mut settings = Settings::default();
    let project = settings.select(dir.path().to_owned());
    let mut form = Templates::default();
    for scope in [None, Some(project)] {
        form.select(None, &settings);
        form.scope = scope.map_or(Scope::Global, |id| Scope::Project(Some(id)));
        form.insert(Field::Name, "Build", settings.lang);
        form.insert(Field::Command, "cargo check", settings.lang);
        form.save_to(&mut settings, None).unwrap();
    }
    let global = settings.templates[0].id;
    let scoped = settings.templates[1].id;
    assert_ne!(global, scoped);
    assert!(!form.dirty(&settings));
    form.scope = Scope::Global;
    assert!(form.save_to(&mut settings, None).is_err());
    form.scope = Scope::Project(Some(project));
    form.command_code.buffer.select_all();
    form.insert(Field::Command, "cargo test", settings.lang);
    settings.templates.swap(0, 1);
    form.save_to(&mut settings, None).unwrap();
    settings.save(&path)?;
    let mut settings = Settings::load(&path)?;
    assert_eq!(settings.templates[0].id, scoped);
    assert_eq!(settings.templates[0].command, "cargo test");
    assert_eq!(settings.templates[1].command, "cargo check");
    assert!(!form.delete(Key::Saved(global), &mut settings));
    settings.last = None;
    assert!(!form.delete(Key::Saved(scoped), &mut settings));
    assert!(form.save_to(&mut settings, None).is_err());
    settings.last = Some(project);
    assert!(form.delete(Key::Saved(scoped), &mut settings));
    assert_eq!(settings.templates.len(), 1);
    assert_eq!(settings.templates[0].id, global);
    let mut reopened = Settings::load(&path)?;
    reopened.remove(project);
    assert_eq!(reopened.templates.len(), 1);
    assert_eq!(reopened.templates[0].id, global);
    Ok(())
}

#[test]
fn sessions_survive_page_changes_but_never_serialize_or_move_between_tabs() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut settings = Settings::default();
    let project = settings.select(tmp.path().join("real"));
    let before = serde_json::to_vec(&settings)?;
    let mut form = Templates::default();
    form.change_scope(Scope::Session { tab: 12, project });
    form.insert(Field::Name, "local", settings.lang);
    form.insert(Field::Command, "echo session", settings.lang);
    assert!(form.save_to(&mut settings, None).is_err());
    assert!(form.save_to(&mut settings, Some(13)).is_err());
    form.save_to(&mut settings, Some(12)).unwrap();
    let key = form.id.unwrap();
    assert_eq!(form.shell, Some(12));
    form.blur();
    assert_eq!(form.entries(&settings, Some(12)).count(), 1);
    assert_eq!(form.entries(&settings, Some(13)).count(), 0);
    assert_eq!(form.entries(&settings, None).count(), 0);
    form.select(Some(key), &settings);
    form.change_scope(Scope::Global);
    assert_eq!(form.scope.tab(), Some(12));
    form.command_code.buffer.select_all();
    form.insert(Field::Command, "echo updated", settings.lang);
    form.save_to(&mut settings, Some(12)).unwrap();
    assert_eq!(form.saved(&settings).unwrap().command, "echo updated");
    assert_eq!(serde_json::to_vec(&settings)?, before);
    form.drop_tab(13);
    assert!(form.saved(&settings).is_some());
    form.drop_tab(12);
    assert!(form.saved(&settings).is_none());
    assert!(form.save_to(&mut settings, Some(12)).is_err());
    assert!(!form.delete(key, &mut settings));
    Ok(())
}

#[test]
fn session_names_are_unique_per_tab_and_cannot_clobber_workspace_ids() {
    let mut prefs = Settings::default();
    let project = prefs.select("demo".into());
    let mut form = Templates::default();
    for tab in [1, 2, 3] {
        form.select(None, &prefs);
        form.change_scope(Scope::Session { tab, project });
        form.insert(Field::Name, "Build", prefs.lang);
        form.insert(Field::Command, "test", prefs.lang);
        form.save_to(&mut prefs, Some(tab)).unwrap();
    }
    form.select(None, &prefs);
    form.change_scope(Scope::Session { tab: 1, project });
    form.insert(Field::Name, "Build", prefs.lang);
    form.insert(Field::Command, "duplicate", prefs.lang);
    assert!(form.save_to(&mut prefs, Some(1)).is_err());
    form.select(None, &prefs);
    form.insert(Field::Name, "Build", prefs.lang);
    form.insert(Field::Command, "global", prefs.lang);
    form.save_to(&mut prefs, None).unwrap();
    let key = Key::Session { tab: 2, id: 2 };
    form.select(Some(key), &prefs);
    assert_eq!(form.saved(&prefs).unwrap().command, "test");
    assert!(form.delete(key, &mut prefs));
    assert_eq!(form.entries(&prefs, Some(2)).count(), 1);
    assert_eq!(form.entries(&prefs, Some(3)).count(), 2);
    form.drop_project(project);
    assert!(form.local.items.is_empty());
    assert_eq!(prefs.templates[0].command, "global");
}

#[test]
fn missing_project_scope_cannot_be_saved_as_global() {
    let mut form = Templates::default();
    let mut prefs = Settings::default();
    form.change_scope(Scope::Project(None));
    form.insert(Field::Name, "Test", prefs.lang);
    form.insert(Field::Command, "test", prefs.lang);
    assert!(form.save_to(&mut prefs, None).is_err());
    assert!(prefs.templates.is_empty());
}

#[test]
fn multiline_commands_normalize_crlf_and_insert_variables_at_caret() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("workspace.json");
    let mut prefs = Settings::default();
    let project = prefs.select(dir.path().join("app"));
    prefs.project_mut(project).unwrap().name = "Backend".into();

    let mut form = Templates::default();
    form.select(None, &prefs);
    form.insert(Field::Name, "Deploy", prefs.lang);
    form.insert(Field::Command, "cd \"\"\r\ncargo test ", prefs.lang);
    form.command_code.buffer.jump(4, false);
    form.insert(Field::Command, "${projectPath}", prefs.lang);
    form.command_code
        .buffer
        .jump(form.command_code.raw().len(), false);
    form.insert(Field::Command, " # ${projectName}", prefs.lang);
    form.save_to(&mut prefs, None).unwrap();

    prefs.save(&file)?;
    let prefs = Settings::load(&file)?;
    let saved = &prefs.templates[0];
    assert_eq!(
        saved.command,
        "cd \"${projectPath}\"\ncargo test  # ${projectName}"
    );
    assert_eq!(saved.line_count(), 2);
    assert!(saved.has_variables());
    let expected = format!(
        "cd \"{}\"\ncargo test  # Backend",
        dir.path().join("app").display()
    );
    assert_eq!(
        saved.expand(prefs.project(project), prefs.lang).unwrap(),
        expected
    );
    Ok(())
}

#[test]
fn categories_and_pinned_roundtrip_leniently_and_skip_defaults() -> anyhow::Result<()> {
    let legacy_json = r#"{
        "id": 7,
        "project": null,
        "name": "Status",
        "command": "git status",
        "description": ""
    }"#;
    let legacy: Template = serde_json::from_str(legacy_json)?;
    assert_eq!(legacy.category, "");
    assert!(!legacy.pinned);
    assert!(legacy.tags.is_empty());
    assert_eq!(legacy.use_count, 0);
    assert_eq!(legacy.last_used_at, None);
    assert!(legacy.valid());

    let serialized = serde_json::to_string(&legacy)?;
    assert!(!serialized.contains("category"));
    assert!(!serialized.contains("pinned"));
    assert!(!serialized.contains("description"));
    assert!(!serialized.contains("tags"));
    assert!(!serialized.contains("use_count"));
    assert!(!serialized.contains("last_used_at"));

    let mut prefs = Settings::default();
    let mut form = Templates::default();
    form.select(None, &prefs);
    form.insert(Field::Name, "Zebra", prefs.lang);
    form.insert(Field::Category, "  Git  ", prefs.lang);
    form.insert(Field::Command, "git log -n 5", prefs.lang);
    form.pinned = true;
    form.save_to(&mut prefs, None).unwrap();

    let saved = &prefs.templates[0];
    assert_eq!(saved.category, "Git");
    assert!(saved.pinned);
    assert!(saved.matches("git", &prefs));
    assert!(!form.dirty(&prefs));
    assert!(!form.show_description);
    Ok(())
}

#[test]
fn non_bracketed_multiline_insert_is_blocked_for_safety() {
    assert_eq!(
        insert_payload("echo ok", TermMode::empty()),
        Ok(b"echo ok".to_vec())
    );
    assert_eq!(
        insert_payload("echo a\necho b", TermMode::empty()),
        Err(InsertError::NeedsBracketedPaste)
    );
    assert_eq!(
        insert_payload("echo a\necho b", TermMode::BRACKETED_PASTE),
        Ok(b"\x1b[200~echo a\necho b\x1b[201~".to_vec())
    );
    assert_eq!(
        insert_payload("echo ok", TermMode::ALT_SCREEN),
        Err(InsertError::AltScreen)
    );
}

#[test]
fn pinned_first_ordering_and_category_filtering_apply_consistently() {
    let mut prefs = Settings::default();
    let mut form = Templates::default();
    for (name, category, pinned) in [
        ("Alpha", "Git", false),
        ("Zeta", "Docker", true),
        ("Beta", "git", true),
    ] {
        form.select(None, &prefs);
        form.insert(Field::Name, name, prefs.lang);
        form.insert(Field::Category, category, prefs.lang);
        form.insert(Field::Command, "echo ok", prefs.lang);
        form.pinned = pinned;
        form.save_to(&mut prefs, None).unwrap();
    }
    let mut items: Vec<_> = form.entries(&prefs, None).collect();
    items.sort_by(|&a, &b| compare_templates(a, b));
    let names: Vec<_> = items.iter().map(|(_, t)| t.name.as_str()).collect();
    assert_eq!(names, vec!["Beta", "Zeta", "Alpha"]);
    let git_only: Vec<_> = items
        .iter()
        .filter(|(_, t)| t.category.to_lowercase() == "git")
        .map(|(_, t)| t.name.as_str())
        .collect();
    assert_eq!(git_only, vec!["Beta", "Alpha"]);
}

#[test]
fn tags_parse_dedup_search_validate_and_roundtrip() -> anyhow::Result<()> {
    let parsed = parse_tags("git，方案 排查, Git, 方案, a, b, c, d, e, f, g");
    assert_eq!(parsed.len(), MAX_TAGS);
    assert_eq!(parsed, vec!["git", "方案", "排查", "a", "b", "c", "d", "e"]);
    assert_eq!(format_tags(&["git".into(), "方案".into()]), "git, 方案");

    let long = parse_tags(&"超".repeat(MAX_TAG_CHARS + 5));
    assert_eq!(long[0].chars().count(), MAX_TAG_CHARS);

    let dir = tempfile::tempdir()?;
    let file = dir.path().join("workspace.json");
    let mut prefs = Settings::default();
    let mut form = Templates::default();
    form.select(None, &prefs);
    form.insert(Field::Name, "核对进度", prefs.lang);
    form.insert(Field::Category, "推进规划", prefs.lang);
    form.insert(Field::Tags, "进度，git  只读", prefs.lang);
    form.insert(Field::Command, "git status", prefs.lang);
    form.save_to(&mut prefs, None).unwrap();
    let id = form.id.unwrap();
    assert!(!form.dirty(&prefs));
    assert!(form.saved(&prefs).unwrap().matches("只读", &prefs));
    assert!(form.saved(&prefs).unwrap().matches("git", &prefs));

    form.line_mut(Field::Tags).unwrap().collapse_selection();
    form.insert(Field::Tags, ", 方案", prefs.lang);
    assert!(form.dirty(&prefs));
    form.save_to(&mut prefs, None).unwrap();

    prefs.save(&file)?;
    let prefs = Settings::load(&file)?;
    form.blur();
    form.select(Some(id), &prefs);
    assert_eq!(
        form.saved(&prefs).unwrap().tags,
        vec!["进度", "git", "只读", "方案"]
    );
    assert_eq!(form.value(Field::Tags), "进度, git, 只读, 方案");
    assert!(!form.dirty(&prefs));

    let mut invalid = entry("git status");
    invalid.tags = vec!["bad\ntag".into()];
    assert!(!invalid.valid());
    invalid.tags = (0..=MAX_TAGS).map(|i| format!("t{i}")).collect();
    assert!(!invalid.valid());
    Ok(())
}

#[test]
fn usage_tracking_ranks_templates_and_survives_edits() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("workspace.json");
    let mut prefs = Settings::default();
    let project = prefs.select(dir.path().join("app"));
    let mut form = Templates::default();

    for (name, pinned) in [("Unused", false), ("Once", false), ("Twice", false), ("Pinned", true)] {
        form.select(None, &prefs);
        form.insert(Field::Name, name, prefs.lang);
        form.insert(Field::Command, "echo ok", prefs.lang);
        form.pinned = pinned;
        form.save_to(&mut prefs, None).unwrap();
    }
    let once = Key::Saved(prefs.templates[1].id);
    let twice = Key::Saved(prefs.templates[2].id);

    assert!(form.record_use(once, &mut prefs, 100));
    assert!(form.record_use(twice, &mut prefs, 90));
    assert!(form.record_use(twice, &mut prefs, 95));

    // Also verify session usage tracking
    form.select(None, &prefs);
    form.change_scope(Scope::Session { tab: 7, project });
    form.insert(Field::Name, "SessionCmd", prefs.lang);
    form.insert(Field::Command, "pwd", prefs.lang);
    form.save_to(&mut prefs, Some(7)).unwrap();
    let sess = form.id.unwrap();
    assert!(form.record_use(sess, &mut prefs, 200));
    assert_eq!(form.saved(&prefs).unwrap().use_count, 1);
    assert_eq!(form.saved(&prefs).unwrap().last_used_at, Some(200));

    // Editing an existing template preserves use_count and last_used_at
    form.select(Some(twice), &prefs);
    form.command_code.buffer.select_all();
    form.insert(Field::Command, "echo updated", prefs.lang);
    form.save_to(&mut prefs, None).unwrap();
    assert_eq!(form.saved(&prefs).unwrap().use_count, 2);
    assert_eq!(form.saved(&prefs).unwrap().last_used_at, Some(95));

    // Session edit also preserves usage stats
    form.select(Some(sess), &prefs);
    form.command_code.buffer.select_all();
    form.insert(Field::Command, "pwd -P", prefs.lang);
    form.save_to(&mut prefs, Some(7)).unwrap();
    assert_eq!(form.saved(&prefs).unwrap().use_count, 1);
    assert_eq!(form.saved(&prefs).unwrap().last_used_at, Some(200));

    // Saved usage stats persist across save & reload
    prefs.save(&file)?;
    let prefs = Settings::load(&file)?;
    let mut items: Vec<_> = form.entries(&prefs, None).collect();
    items.sort_by(|&a, &b| compare_templates(a, b));
    let ranked: Vec<_> = items.iter().map(|(_, t)| t.name.as_str()).collect();
    assert_eq!(ranked, vec!["Pinned", "Twice", "Once", "Unused"]);

    // Frequent tab includes pinned or use_count > 0
    let frequent: Vec<_> = items
        .iter()
        .filter(|(_, t)| t.pinned || t.use_count > 0)
        .map(|(_, t)| t.name.as_str())
        .collect();
    assert_eq!(frequent, vec!["Pinned", "Twice", "Once"]);
    Ok(())
}
