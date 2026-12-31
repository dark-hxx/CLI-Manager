use super::*;

#[test]
fn paths_map_between_windows_and_linux_without_guessing() {
    crate::wsl::mounts::fixture();
    for (raw, distro, dir) in [
        (
            r"\\wsl.localhost\Ubuntu-24.04\home\a",
            "Ubuntu-24.04",
            "/home/a",
        ),
        (r"\\wsl$\Debian\home\a\", "Debian", "/home/a"),
        (
            r"\\?\UNC\wsl.localhost\Debian\srv\项目 目录",
            "Debian",
            "/srv/项目 目录",
        ),
        (r"\\WSL.LOCALHOST\Debian", "Debian", "/"),
        ("//wsl$/Debian/etc", "Debian", "/etc"),
    ] {
        assert_eq!(
            unc(Path::new(raw)),
            Some((distro.into(), dir.into())),
            "{raw}"
        );
    }
    for raw in [
        r"\\server\share\a",
        r"\\wsl$\",
        r"\\wsl$\-bad\home",
        r"\\wsl$\Debian\home\..\root",
        r"C:\wsl$\Debian",
    ] {
        assert_eq!(unc(Path::new(raw)), None, "{raw}");
    }
    assert_eq!(
        drive_to_linux(Path::new(r"D:\a b\c")).unwrap(),
        "/mnt/d/a b/c"
    );
    assert_eq!(drive_to_linux(Path::new(r"\\?\D:\a")).unwrap(), "/mnt/d/a");
    assert_eq!(drive_to_linux(Path::new(r"F:\")).unwrap(), "/mnt/f");
    assert!(drive_to_linux(Path::new("C:relative")).is_none());
    assert_eq!(linux_to_drive("/mnt/c").unwrap(), Path::new(r"C:\"));
    assert_eq!(linux_to_drive("/mnt/d/a b").unwrap(), Path::new(r"D:\a b"));
    assert!(linux_to_drive("/mnt/data/a").is_none() && linux_to_drive("/home/a").is_none());
    assert_eq!(
        to_unc("Debian", "/home/a").unwrap(),
        Path::new(r"\\wsl.localhost\Debian\home\a")
    );
    assert!(to_unc("Debian", "relative").is_none() && to_unc("Debian", "/a:b").is_none());
}

#[test]
fn a_place_refuses_files_from_another_distribution() {
    crate::wsl::mounts::fixture();
    let place = Place::of(Path::new(r"\\wsl$\Debian\srv\app")).unwrap();
    assert_eq!(
        place.translate(Path::new(r"C:\Temp\a.json")).unwrap(),
        "/mnt/c/Temp/a.json"
    );
    let other = |raw: &str| place.translate(Path::new(raw));
    assert_eq!(other(r"\\wsl.localhost\debian\etc").unwrap(), "/etc");
    assert!(other(r"\\wsl.localhost\Ubuntu\etc").is_none());
    assert!(other(r"\\server\share").is_none());
}

#[test]
fn quoting_round_trips_through_windows_argv_rules() {
    use windows_sys::Win32::{Foundation::LocalFree, UI::Shell::CommandLineToArgvW};
    let args = [
        "plain",
        "",
        "a b",
        r#"say "hi""#,
        r"C:\dir\",
        r#"tail\\" x"#,
        "line\none",
        LOGIN,
        ENTER,
    ];
    let line = std::iter::once("wsl.exe".to_owned())
        .chain(args.iter().map(|arg| quote(arg)))
        .collect::<Vec<_>>()
        .join(" ");
    let wide: Vec<u16> = line.encode_utf16().chain([0]).collect();
    let mut count = 0;
    // SAFETY: 输入以 NUL 结尾；返回的指针数组在 LocalFree 前有效。
    let parsed: Vec<String> = unsafe {
        let list = CommandLineToArgvW(wide.as_ptr(), &mut count);
        assert!(!list.is_null());
        let parsed = (1..count as usize)
            .map(|n| {
                let item = *list.add(n);
                let len = (0..).take_while(|i| *item.add(*i) != 0).count();
                String::from_utf16(std::slice::from_raw_parts(item, len)).unwrap()
            })
            .collect();
        LocalFree(list.cast());
        parsed
    };
    assert_eq!(parsed, args);
}

// 没有发行版的机器也能核对脚本语义：Git for Windows 自带 POSIX sh。
fn posix_shell() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let project = std::env::temp_dir();
    let bash = crate::platform::shell::program_path(&project, crate::model::Tool::GitBash, &path);
    let sh = bash.ok()?.parent()?.parent()?.join("usr/bin/sh.exe");
    sh.is_file().then_some(sh)
}

pub(crate) fn script(
    args: &[&str],
    input: &[u8],
    env: &[(&str, &str)],
    dir: &Path,
) -> Option<Output> {
    let sh = posix_shell()?;
    let bin = sh.parent()?.to_owned();
    let mut cmd = Command::new(&sh);
    cmd.args(args).envs(env.iter().copied()).current_dir(dir);
    cmd.env("PATH", bin).env("HOME", dir);
    // 独立的隐藏控制台，避免并行 PTY 测试发出的 Ctrl+C 传到这里。
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0200);
    Some(collect(cmd, input, 4096, Duration::from_secs(20)).unwrap())
}

#[test]
fn login_script_restores_launch_values_after_the_user_profile_changes_them() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join(".bash_profile"),
        "export TEST_VALUE=profile FROM_PROFILE=yes\ncd /\n",
    )
    .unwrap();
    std::fs::write(home.path().join("marker"), "").unwrap();
    let names = ["TEST_VALUE".to_owned(), "bad-name;exit".to_owned()];
    let show = r#"[ -e marker ] && printf '%s|' here "$TEST_VALUE" "$FROM_PROFILE" "$@""#;
    let args = ["-c", show, "x", "two words", "$HOME", r#"q"q r"#].map(str::to_owned);
    let command = login_command(&names, "sh", &args);
    assert!(!command[5].contains("bad"));
    let args: Vec<&str> = command[1..].iter().map(String::as_str).collect();
    let env = [("TEST_VALUE", "launch value"), ("SHELL", "/usr/bin/bash")];
    let Some(out) = script(&args, b"", &env, home.path()) else {
        return;
    };
    assert_eq!(
        String::from_utf8_lossy(&out.bytes),
        r#"here|launch value|yes|two words|$HOME|q"q r|"#
    );
    let command = login_command(&[], "cli-manager-missing-cli", &[]);
    let args: Vec<&str> = command[1..].iter().map(String::as_str).collect();
    let out = script(&args, b"", &env, home.path()).unwrap();
    assert_eq!(out.code, Some(127));
}

#[test]
fn login_script_preserves_wslenv_and_agent_channel_after_profile_overwrites() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join(".bash_profile"),
        "export WSLENV=OTHER CLI_MANAGER_AGENT_CHANNEL=stale\n",
    )
    .unwrap();
    let names = [
        "WSLENV".to_owned(),
        "CLI_MANAGER_AGENT_CHANNEL".to_owned(),
        "COLORTERM".to_owned(),
    ];
    let args = [
        "-c",
        r#"printf '%s|%s' "$WSLENV" "$CLI_MANAGER_AGENT_CHANNEL""#,
    ]
    .map(str::to_owned);
    let command = login_command(&names, "sh", &args);
    let args: Vec<&str> = command[1..].iter().map(String::as_str).collect();
    let env = [
        ("WSLENV", "CLI_MANAGER_AGENT_CHANNEL:COLORTERM"),
        ("CLI_MANAGER_AGENT_CHANNEL", "cli-manager-agent-test1234"),
        ("COLORTERM", "truecolor"),
        ("SHELL", "/usr/bin/bash"),
    ];
    let Some(out) = script(&args, b"", &env, home.path()) else {
        return;
    };
    assert_eq!(
        String::from_utf8_lossy(&out.bytes),
        "CLI_MANAGER_AGENT_CHANNEL:COLORTERM|cli-manager-agent-test1234"
    );
}

#[test]
fn guarded_replace_rejects_a_file_changed_after_it_was_read() {
    use sha2::{Digest, Sha256};
    let sum = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let dir = tempfile::tempdir().unwrap();
    let target = "sub/a.toml";
    let write = |old: &str, new: &[u8]| {
        let args = ["-c", REPLACE, "x", target, old, &sum(new)];
        script(&args, new, &[], dir.path()).map(|out| out.code)
    };
    let Some(code) = write("-", b"one") else {
        return;
    };
    assert_eq!(code, Some(0));
    assert_eq!(write("-", b"two"), Some(Some(45)));
    assert_eq!(write(&sum(b"stale"), b"two"), Some(Some(45)));
    assert_eq!(write(&sum(b"one"), b"two"), Some(Some(0)));
    let read = |path| script(&["-c", READ, "x", path], b"", &[], dir.path()).unwrap();
    assert_eq!(read(target).bytes, b"two");
    assert_eq!(read("missing").code, Some(44));
    assert_eq!(
        std::fs::read_dir(dir.path().join("sub")).unwrap().count(),
        1
    );
}

#[test]
fn record_listing_skips_internal_folders_and_keeps_time_order() {
    let tmp = tempfile::tempdir().unwrap();
    for name in [
        "a/one.jsonl",
        "a/b/two.jsonl",
        "a/subagents/skip.jsonl",
        ".hidden/skip.jsonl",
        "a/note.txt",
    ] {
        let path = tmp.path().join("records").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, name).unwrap();
    }
    let newest = std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    std::fs::File::options()
        .write(true)
        .open(tmp.path().join("records/a/b/two.jsonl"))
        .unwrap()
        .set_modified(newest)
        .unwrap();
    let list = |dir: &str| script(&["-c", FIND, "cli-manager", dir, "5"], b"", &[], tmp.path());
    let Some(out) = list("records") else { return };
    let root = to_unc("Ubuntu", "/home/test/records").unwrap();
    let (found, partial) = records(&root, out, 4096).unwrap();
    assert!(!partial);
    let paths: Vec<_> = found.iter().map(|item| item.path.clone()).collect();
    assert_eq!(
        paths,
        [root.join(r"a\b\two.jsonl"), root.join(r"a\one.jsonl")]
    );
    assert_eq!((found[0].modified, found[0].size), (newest, 13));
    let named = script(&["-c", FIND, "cli-manager", "records", "5", "*two.jsonl"], b"", &[], tmp.path())
        .unwrap();
    let (named_found, _) = records(&root, named, 4096).unwrap();
    assert_eq!(
        named_found.iter().map(|i| i.path.clone()).collect::<Vec<_>>(),
        [root.join(r"a\b\two.jsonl")]
    );
    // 目录还没有创建不是错误，其他失败不能当作空目录。
    let missing = records(&root, list("missing").unwrap(), 4096).unwrap();
    assert!(missing.0.is_empty() && !missing.1);
    let failed = Output {
        code: Some(1),
        bytes: Vec::new(),
    };
    assert!(records(&root, failed, 4096).is_err());
    let cut = Output {
        code: Some(0),
        bytes: b"1.5/2/a.jsonl\x001.5/2/b".to_vec(),
    };
    let (found, partial) = records(&root, cut, 22).unwrap();
    assert!(partial && found.len() == 1);
}

#[test]
fn folder_listing_keeps_kinds_and_never_reports_failure_as_empty() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("a b/deep")).unwrap();
    std::fs::write(tmp.path().join("a b/文件.txt"), "x").unwrap();
    let list = |dir: &str| script(&["-c", LIST, "cli-manager", dir], b"", &[], tmp.path());
    let Some(out) = list("a b") else { return };
    let (mut items, partial) = listed(out, 4096).unwrap();
    items.sort();
    assert!(!partial);
    assert_eq!(items, [(false, "文件.txt".into()), (true, "deep".into())]);
    assert!(listed(list("missing").unwrap(), 4096).is_err());
    let cut = Output {
        code: Some(0),
        bytes: b"f/a\0f/b:c\0d/x".to_vec(),
    };
    assert_eq!(
        listed(cut, 4096).unwrap(),
        (vec![(false, "a".into())], true)
    );
}

#[test]
fn project_input_accepts_linux_paths_only_as_wsl() {
    crate::wsl::mounts::fixture();
    assert!(linux_input(Path::new("/home/test/app")));
    for path in ["//server/share", r"D:\work", "home/test", "/a/../b"] {
        assert!(!linux_input(Path::new(path)), "{path}");
    }
    let mounted = project_folder(Path::new("/mnt/d/work")).unwrap().unwrap();
    assert_eq!(mounted, Path::new(r"D:\work"));
    assert!(project_folder(Path::new(r"D:\work")).is_none());
    assert!(project_folder(Path::new(r"\\server\share")).is_none());
}

#[test]
fn record_directories_follow_the_distribution_that_wrote_them() {
    crate::wsl::mounts::fixture();
    let file = to_unc("Ubuntu", "/home/test/.codex/sessions/a.jsonl").unwrap();
    let dir = |file: &Path, dir: &str| record_dir(file, dir.into());
    assert_eq!(
        dir(&file, "/home/test/app"),
        to_unc("Ubuntu", "/home/test/app").unwrap()
    );
    assert_eq!(dir(&file, "/mnt/d/app"), Path::new(r"D:\app"));
    let local = Path::new(r"C:\Users\test\a.jsonl");
    assert_eq!(dir(local, "/home/test"), Path::new("/home/test"));
}

#[cfg(windows)]
struct WslTemp {
    place: Place,
    path: String,
}

#[cfg(windows)]
impl WslTemp {
    fn create(distro: &str) -> Option<Self> {
        let place = Place {
            distro: Some(distro.to_owned()),
            dir: "/tmp".into(),
        };
        let output = place
            .run(
                &["/usr/bin/mktemp", "-d", "/tmp/fardock-wsl-safety.XXXXXX"],
                b"",
                512,
            )
            .ok()?;
        if output.code != Some(0) {
            return None;
        }
        let path = String::from_utf8(output.bytes).ok()?.trim().to_owned();
        (path.starts_with("/tmp/fardock-wsl-safety.") && !path.contains(char::is_control))
            .then_some(Self { place, path })
    }
}

#[cfg(windows)]
impl Drop for WslTemp {
    fn drop(&mut self) {
        let _ = self
            .place
            .run(&["/usr/bin/rm", "-rf", "--", &self.path], b"", 64);
    }
}

#[cfg(all(windows, test))]
#[test]
#[ignore = "requires a registered Linux WSL distribution; run manually on Windows"]
fn wsl_archive_primitives_stream_restore_without_clobbering_or_following_links()
-> std::io::Result<()> {
    use sha1::{Digest, Sha1};

    let distro = crate::settings::native::wsl::list()
        .into_iter()
        .find(|name| !name.to_ascii_lowercase().starts_with("docker"))
        .ok_or(std::io::ErrorKind::NotFound)?;
    let temp = WslTemp::create(&distro).ok_or(std::io::ErrorKind::NotFound)?;
    let path = format!("{}/session.jsonl", temp.path);
    let original = b"original session bytes\n";
    temp.place.replace(&path, None, original)?;
    let stamp = temp
        .place
        .fingerprint(&path)?
        .ok_or(std::io::ErrorKind::NotFound)?;

    temp.place.replace(&path, Some(original), b"changed")?;
    assert!(temp.place.remove_file_if_unchanged(&path, &stamp).is_err());
    assert_eq!(
        temp.place.read(&path, 1024)?.as_deref(),
        Some(b"changed".as_slice())
    );

    let changed = b"changed";
    let digest: [u8; 20] = Sha1::digest(changed).into();
    temp.place
        .create_file_from_reader(
            &path,
            std::io::Cursor::new(changed.to_vec()),
            changed.len() as u64,
            stamp.modified_seconds,
            &digest,
        )
        .expect_err("restore must not replace an existing session");
    assert_eq!(
        temp.place.read(&path, 1024)?.as_deref(),
        Some(changed.as_slice())
    );

    temp.place.remove_file_if_unchanged(
        &path,
        &temp
            .place
            .fingerprint(&path)?
            .ok_or(std::io::ErrorKind::NotFound)?,
    )?;
    temp.place.create_file_from_reader(
        &path,
        std::io::Cursor::new(original.to_vec()),
        original.len() as u64,
        stamp.modified_seconds,
        &stamp.digest,
    )?;
    assert_eq!(
        temp.place.read(&path, 1024)?.as_deref(),
        Some(original.as_slice())
    );

    let alias = format!("{}/alias", temp.path);
    temp.place
        .run(&["/usr/bin/ln", "-s", &temp.path, &alias], b"", 64)?;
    let through_link = format!("{alias}/other.jsonl");
    assert!(
        temp.place
            .create_file_from_reader(
                &through_link,
                std::io::Cursor::new(Vec::<u8>::new()),
                0,
                stamp.modified_seconds,
                &Sha1::digest([]).into(),
            )
            .is_err()
    );
    Ok(())
}
