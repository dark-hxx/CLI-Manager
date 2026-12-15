use super::*;

fn entry(command: &str) -> Template {
    Template {
        id: 1,
        project: None,
        name: "Build".into(),
        command: command.into(),
        description: "前端服务".into(),
    }
}

#[test]
fn scope_search_and_expansion_are_project_specific_and_one_pass() {
    let mut settings = Settings::default();
    let id = settings.select(r"C:\代码 工作区".into());
    settings.project_mut(id).unwrap().name = "服务-${projectPath}".into();
    let mut t = entry(r#"echo "${projectName}" $HOME "${projectPath}" $?"#);
    assert!(t.matches("build", &settings));
    assert!(t.matches("前端", &settings));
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
    for command in [
        " ",
        "echo\n",
        "echo\r",
        "\t",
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
    form.insert(Field::Command, "\r\necho", settings.lang);
    assert!(form.error.is_some());
    assert_eq!(form.value(Field::Command), "git status");
    settings.project_mut(id).unwrap().name = "example\r".to_owned();
    let t = entry("echo ${projectName}");
    assert!(t.expand(settings.project(id), settings.lang).is_err());
    settings.project_mut(id).unwrap().name = "x".repeat(16 * 1024);
    assert!(t.expand(settings.project(id), settings.lang).is_err());
}

#[test]
fn blank_global_template_never_uses_description_as_command() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("workspace.json");
    let mut prefs = Settings::default();
    let project = prefs.select(tmp.path().join("demo"));
    let mut form = Templates::default();
    form.insert(Field::Name, "  Build  ", prefs.lang);
    form.insert(Field::Description, "  echo 备注  ", prefs.lang);
    form.insert(Field::Command, "    ", prefs.lang);
    form.save_to(&mut prefs, None).unwrap();
    let key = form.id.unwrap();
    prefs.save(&file)?;
    let mut prefs = Settings::load(&file)?;
    let saved = &prefs.templates[0];
    assert!(saved.valid());
    assert_eq!(saved.name, "Build");
    assert_eq!(saved.description, "echo 备注");
    assert_eq!(saved.command, "");
    assert!(saved.matches("备注", &prefs));
    assert!(saved.preview(&prefs).is_err());
    assert!(saved.expand(prefs.project(project), prefs.lang).is_err());

    form.select(None, &prefs);
    form.insert(Field::Name, "build", prefs.lang);
    form.insert(Field::Command, "echo command", prefs.lang);
    assert!(form.save_to(&mut prefs, None).is_err());
    form.select(Some(key), &prefs);
    form.insert(Field::Command, "echo command", prefs.lang);
    form.save_to(&mut prefs, None).unwrap();
    assert_eq!(form.id, Some(key));
    assert_eq!(prefs.templates.len(), 1);
    assert_eq!(
        form.saved(&prefs).unwrap().preview(&prefs).unwrap(),
        "echo command"
    );
    form.lines[Field::Command as usize].edit("delete");
    form.save_to(&mut prefs, None).unwrap();
    assert!(form.saved(&prefs).unwrap().preview(&prefs).is_err());
    assert!(form.delete(key, &mut prefs));
    assert!(prefs.templates.is_empty());
    Ok(())
}

#[test]
fn only_named_global_templates_allow_empty_commands() {
    let mut prefs = Settings::default();
    let project = prefs.select("demo".into());
    let mut form = Templates::default();
    assert!(form.save_to(&mut prefs, None).is_err());
    form.insert(Field::Name, "Name", prefs.lang);
    for scope in [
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
    form.select(Some(Key::Saved(prefs.templates[0].id)), &prefs);
    assert!(form.filter == Filter::Global);
    form.save_to(&mut prefs, Some(9)).unwrap();
    assert!(form.filter == Filter::Global);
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
    assert!(!form.accepts_shell(Some(1), 1, Tool::Ssh));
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
