use super::*;

#[test]
fn github_sources_keep_the_full_ref_and_bound_the_subdirectory() {
    let repo = Repository::parse([
        "https://github.com/example/repo.git/tree/release/v2/skills/a%20b",
        "release/v2",
        "",
    ])
    .unwrap();
    assert_eq!(repo.label(), "example/repo");
    assert_eq!(repo.reference, "release/v2");
    assert_eq!(repo.directory, "skills/a b");
    assert_eq!(
        Repository::parse(["owner/repo", "", ""]).unwrap().reference,
        "HEAD"
    );
    assert_eq!(
        Repository::parse(["https://github.com/o/r/blob/main/SKILL.md", "", ""])
            .unwrap()
            .directory,
        ""
    );
    for bad in [
        ["https://github.com.evil.test/o/r", "", ""],
        ["https://github.com@other.com/o/r", "", ""],
        ["http://github.com/o/r", "", ""],
        ["o/r?ref=other", "", ""],
        ["o/r/tree/main/%2e%2e", "", ""],
        ["o/r/tree/main/a%2Fb", "", ""],
        ["o/r/blob/main/README.md", "", ""],
        ["o/r/tree/main/one", "", "two"],
        ["o/r", "../main", ""],
        ["o/r", "", "../other"],
        ["o/r", "", "C:/dir"],
        ["o/r", "", "/dir"],
        ["o/r", "", "skills/NUL.txt"],
    ] {
        assert!(Repository::parse(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn cancel_invalidates_the_download_but_keeps_the_source_editable() {
    let mut dialog = Dialog {
        focus: Some(0),
        ..Default::default()
    };
    dialog.insert("org/repo\r\n", Language::English);
    dialog.insert("bad\ntext", Language::English);
    assert!(dialog.error.is_some());
    assert_eq!(dialog.fields[0].query, "org/repo");
    dialog.focus = None;
    let owner = Arc::new(());
    let task = Arc::downgrade(&owner);
    dialog.pending = Some(owner);
    assert!(!dialog.back());
    assert!(task.upgrade().is_none());
    assert_eq!(dialog.focus, Some(0));
    assert!(dialog.back());
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn review_publish_reimport_and_project_copy_are_separate_steps() -> anyhow::Result<()> {
    use deploy::{Agent, Request, Source, Status};
    use repository::Bundle;
    use std::{fs, path::Path};
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("work space");
    let cli = dir.path().join(".codex");
    let project = dir.path().join("临时项目");
    for path in [&root, &cli, &project] {
        fs::create_dir(path)?;
    }
    let mut library = Library::default();
    let manifest = "---\nname: demo\ndescription: A demo\nmetadata:\n  version: '2.1'\n---\nText";
    let bundle = Bundle {
        name: "demo".into(),
        directory: "skills/demo".into(),
        files: deploy::Tree::from([
            ("SKILL.md".into(), Some(manifest.as_bytes().to_owned())),
            ("assets".into(), None),
            ("assets/data.bin".into(), Some(vec![0, 42, 255])),
        ]),
        manifest: manifest.into(),
    };
    let preview = Preview {
        repo: Repository::parse(["org/repo", "", ""]).unwrap(),
        commit: "a".repeat(40),
        packages: vec![],
    };
    let lang = Language::English;
    let plan = Plan::new(
        &root,
        &preview,
        vec![bundle],
        Some((Tool::Codex, cli.clone())),
        &library,
        lang,
    )
    .unwrap();
    assert!(!root.join("skills").exists() && !cli.join("skills").exists());
    let first = plan.publish(lang);
    assert!(first.results[0].1, "{:?}", first.results);
    assert_eq!(first.save(&mut library), Ok(true));
    let saved: Library = serde_json::from_str(&serde_json::to_string(&library)?)?;
    let skill = saved.skills[0].clone();
    assert!(saved.valid());
    assert_eq!(saved.records.counts(), 1);
    let terms = saved.records.search(&skill);
    for term in [
        "org/repo",
        "HEAD",
        "skills/demo",
        "2.1",
        "A demo",
        "Codex",
        &preview.commit,
    ] {
        assert!(terms.contains(term), "{term}");
    }
    let json = serde_json::to_value(&saved)?;
    let install = &json["records"][skill.to_str().unwrap()]["installs"][0];
    assert_eq!(install["requested"], "copy");
    assert_eq!(install["actual"], "copy");
    assert_eq!(install["outcome"], "copied");
    assert!(local::skill(&skill));
    assert_eq!(
        fs::read_to_string(cli.join("skills/demo/SKILL.md"))?,
        manifest
    );
    let again = plan.publish(lang);
    assert!(again.results[0].1);
    assert_eq!(again.save(&mut library), Ok(true));
    assert_eq!(library.skills, first.paths);
    assert_eq!(library.records.counts(), 1);
    let json = serde_json::to_value(&library)?;
    let install = &json["records"][skill.to_str().unwrap()]["installs"][0];
    assert_eq!(install["outcome"], "identical");
    assert!(install["actual"].is_null());
    assert_eq!(again.save(&mut library), Ok(false));
    let claude = dir.path().join(".claude");
    fs::create_dir(&claude)?;
    let second = Plan::local(&skill, Tool::Claude, claude.clone()).unwrap();
    assert!(!claude.join("skills").exists());
    let copied = second.publish(lang);
    assert!(copied.results[0].1);
    assert_eq!(copied.save(&mut library), Ok(true));
    assert_eq!(library.records.counts(), 2);
    assert!(library.records.search(&skill).contains("org/repo"));
    let request = Request {
        project: 1,
        root: project.clone(),
        source: Source::Skill(skill.clone(), Agent::Agents),
    };
    let review = request.inspect().unwrap();
    assert_eq!(review.status, Status::Missing);
    assert_eq!(review.install().unwrap().status, Status::Matches);
    assert_eq!(
        fs::read(project.join(".agents/skills/demo/assets/data.bin"))?,
        vec![0, 42, 255]
    );
    fs::write(cli.join("skills/demo/SKILL.md"), "local changes")?;
    let conflict = plan.publish(lang);
    assert!(!conflict.results[0].1);
    assert_eq!(conflict.paths, first.paths);
    assert_eq!(conflict.save(&mut library), Ok(true));
    assert_eq!(library.records.counts(), 1);
    let json = serde_json::to_value(&library)?;
    let installs = &json["records"][skill.to_str().unwrap()]["installs"];
    assert_eq!(installs[0]["outcome"], "conflict");
    assert_eq!(installs[0]["cli"], "Codex");
    assert!(installs[0]["actual"].is_null());
    assert_eq!(installs[1]["cli"], "Claude");
    assert_eq!(installs[1]["outcome"], "copied");
    assert_eq!(
        fs::read_to_string(cli.join("skills/demo/SKILL.md"))?,
        "local changes"
    );
    fs::write(skill.join("SKILL.md"), "different bytes")?;
    assert!(plan.publish(lang).paths.is_empty());
    assert_eq!(
        fs::read_to_string(skill.join("SKILL.md"))?,
        "different bytes"
    );
    assert!(fs::read_dir(&root)?.all(|e| e.unwrap().file_name() == Path::new("skills")));
    library.skills.clear();
    assert!(!library.valid());
    library.records.remove(&skill);
    assert!(library.valid() && library.records.is_empty());
    assert!(claude.join("skills/demo/SKILL.md").is_file());
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn local_skill_confirmation_rechecks_the_whole_bundle_and_keeps_the_origin_unknown()
-> anyhow::Result<()> {
    use std::fs;
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("demo");
    let home = dir.path().join(".codex");
    fs::create_dir(&source)?;
    fs::create_dir(&home)?;
    fs::write(source.join("SKILL.md"), "Demo")?;
    let mut library: Library = serde_json::from_value(serde_json::json!({"skills":[source]}))?;
    assert!(library.records.is_empty());
    assert!(Plan::local(&source, Tool::Cmd, home.clone()).is_err());
    let plan = Plan::local(&source, Tool::Codex, home.clone()).unwrap();
    fs::write(source.join("notes.txt"), "changed")?;
    let cancelled = plan.publish(Language::English);
    assert!(!cancelled.results[0].1);
    assert_eq!(cancelled.save(&mut library), Ok(false));
    assert!(!home.join("skills").exists());
    let plan = Plan::local(&source, Tool::Codex, home.clone()).unwrap();
    let report = plan.publish(Language::English);
    assert!(report.results[0].1);
    assert_eq!(report.save(&mut library), Ok(true));
    assert_eq!(library.records.counts(), 1);
    assert!(!library.records.search(&source).contains("GitHub"));
    assert_eq!(fs::read(home.join("skills/demo/notes.txt"))?, b"changed");
    assert!(Plan::local(&home.join("skills/demo"), Tool::Codex, home.clone()).is_err());
    fs::create_dir(source.join("nested"))?;
    fs::write(source.join("nested/SKILL.md"), "Second skill")?;
    assert!(Plan::local(&source, Tool::Codex, home).is_err());
    Ok(())
}
