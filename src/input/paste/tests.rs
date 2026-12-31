use super::*;
use gpui::{ExternalPaths, Image};
use image::{DynamicImage, ImageFormat};
use std::{fs, io::Cursor};

fn bitmap() -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(3, 2)
        .write_to(&mut bytes, ImageFormat::Bmp)
        .unwrap();
    bytes.into_inner()
}

fn screenshot() -> ClipboardItem {
    ClipboardItem::new_image(&Image::from_bytes(gpui::ImageFormat::Bmp, bitmap()))
}

#[test]
fn paste_prefers_files_then_bitmap_and_never_falls_back_to_unrelated_text() {
    let mut item = screenshot();
    assert!(item.text().is_none()); // 旧逻辑会直接忽略截图
    item.entries.insert(0, "caption".to_string().into());
    assert!(matches!(
        contents(item.clone(), PasteKind::Normal),
        Some(Content::Image(_))
    ));
    let paths = vec![PathBuf::from(r"C:\a.txt"), PathBuf::from(r"D:\b.txt")];
    item.entries
        .push(ClipboardEntry::ExternalPaths(ExternalPaths(
            paths.clone().into(),
        )));
    for kind in [PasteKind::Normal, PasteKind::Image] {
        assert!(matches!(contents(item.clone(),kind), Some(Content::Paths(p)) if p==paths));
    }
    let text = ClipboardItem::new_string("\r\na\r\nb\n".into());
    assert!(contents(text.clone(), PasteKind::Image).is_none());
    assert!(matches!(contents(text, PasteKind::Quoted),Some(Content::Text(s)) if s=="'a\r\nb'"));
}

#[test]
fn attachment_paths_are_quoted_per_terminal() {
    crate::wsl::mounts::fixture();
    let paths = [
        PathBuf::from(r"C:\图 片\a'b.png"),
        PathBuf::from(r"D:\b.png"),
    ];
    let render = |tool, image| Destination::new(tool, image)?.format(&paths);
    assert_eq!(
        render(Tool::Wsl, false).unwrap(),
        r"'/mnt/c/图 片/a'\''b.png' '/mnt/d/b.png'"
    );
    assert_eq!(
        render(Tool::Cmd, false).unwrap(),
        r#""C:\图 片\a'b.png" "D:\b.png""#
    );
    assert_eq!(
        render(Tool::PowerShell, false).unwrap(),
        r"'C:\图 片\a''b.png' 'D:\b.png'"
    );
    let local = if cfg!(target_os = "macos") {
        Tool::Sh
    } else {
        Tool::PowerShell
    };
    assert_eq!(render(Tool::Claude, true), render(local, false));
    for tool in [
        Tool::OpenCode,
        Tool::Pi,
        Tool::Kimi,
        Tool::Gemini,
        Tool::Qwen,
    ] {
        assert_eq!(
            render(tool, true).unwrap(),
            if cfg!(target_os = "macos") {
                r"@'C:\图 片\a'\''b.png' @'D:\b.png'"
            } else {
                r"@'C:\图 片\a''b.png' @'D:\b.png'"
            }
        );
        assert_eq!(render(tool, false), render(local, false));
    }
    let native = if cfg!(target_os = "macos") {
        Tool::Sh
    } else {
        Tool::Cmd
    };
    assert_eq!(render(Tool::Agy, true), render(native, false));
    assert_eq!(render(Tool::Agy, false), render(local, false));
    for tool in [
        Tool::Grok,
        Tool::DeepSeek,
        Tool::Copilot,
        Tool::Cline,
        Tool::ZCode,
    ] {
        assert_eq!(render(tool, true), Err(Issue::UnsupportedTool));
    }
    assert_eq!(
        quote(Path::new(r"\\host\share\a.png"), Tool::Wsl),
        Err(Issue::Path)
    );
    assert_eq!(quote(Path::new("x\nrun"), Tool::Cmd), Err(Issue::Path));
}

#[test]
fn unix_attachment_quotes_preserve_literal_path() {
    let path = Path::new(r#"/tmp/图 片/a'b\"$x.png"#);
    for shell in [Tool::Zsh, Tool::Bash, Tool::Sh] {
        assert_eq!(
            quote(path, shell).unwrap(),
            r#"'/tmp/图 片/a'\''b\"$x.png'"#
        );
        assert_eq!(quote(Path::new("a\nb"), shell), Err(Issue::Path));
    }
    assert_eq!(
        quote(path, Tool::Fish).unwrap(),
        r#"'/tmp/图 片/a\'b\\"$x.png'"#
    );
}

#[test]
fn pasteboard_tiff_is_decoded_as_a_png_attachment() {
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(5, 3)
        .write_to(&mut bytes, ImageFormat::Tiff)
        .unwrap();
    let item = ClipboardItem::new_image(&Image::from_bytes(
        gpui::ImageFormat::Tiff,
        bytes.into_inner(),
    ));
    let dest = Destination::new(Tool::Zsh, true).unwrap();
    let batch = images::convert(contents(item, PasteKind::Normal).unwrap(), &dest).unwrap();
    assert_eq!(image::image_dimensions(&batch.paths[0]).unwrap(), (5, 3));
    assert_eq!(batch.inputs[0], quote(&batch.paths[0], Tool::Zsh).unwrap());
}

#[test]
fn native_bitmap_becomes_png_until_owner_drops() {
    let dest = Destination::new(Tool::Codex, true).unwrap();
    let batch = images::convert(contents(screenshot(), PasteKind::Normal).unwrap(), &dest).unwrap();
    let file = batch.paths[0].to_path_buf();
    assert_eq!(file.extension().unwrap(), "png");
    assert_eq!(image::image_dimensions(&file).unwrap(), (3, 2));
    assert_eq!(batch.inputs, vec![file.to_str().unwrap()]);
    let mut owner = PendingPaste::default();
    owner.attachments.extend(batch.paths);
    assert!(file.exists());
    drop(owner);
    assert!(!file.exists());
}

#[test]
fn invalid_or_oversized_images_are_rejected_before_decoding_pixels() {
    let dest = Destination::new(Tool::Codex, true).unwrap();
    assert!(matches!(
        images::convert(Content::Image(vec![1]), &dest),
        Err(Issue::Unsupported)
    ));
    let mut bytes = bitmap();
    bytes[18..22].copy_from_slice(&8192_u32.to_le_bytes());
    bytes[22..26].copy_from_slice(&6000_u32.to_le_bytes());
    assert!(images::decode_image(&bytes).is_err());
}

#[test]
fn explicit_image_paste_handles_mixed_files_limits_and_late_cancellation() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("图 片.bmp");
    let giant = tmp.path().join("giant.png");
    fs::write(&source, bitmap()).unwrap();
    fs::File::create(&giant)
        .unwrap()
        .set_len(20 * 1024 * 1024 + 1)
        .unwrap();
    let dest = Destination::new(Tool::Gemini, true).unwrap();
    let batch = images::convert(Content::Paths(vec![giant, source.clone()]), &dest).unwrap();
    assert_eq!(batch.warning, Some(Issue::Limit));
    assert!(batch.inputs[0].starts_with("@'"));
    let file = batch.paths[0].to_path_buf();
    drop(batch);
    assert!(source.exists() && !file.exists());
    let batch = images::convert(Content::Paths(vec![source; 9]), &dest).unwrap();
    assert_eq!(batch.paths.len(), 8);
    assert_eq!(batch.warning, Some(Issue::Count));
}

#[test]
fn codex_image_batch_sends_separate_unquoted_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("图 片.bmp");
    fs::write(&source, bitmap()).unwrap();
    let dest = Destination::new(Tool::Codex, true).unwrap();
    let batch = images::convert(Content::Paths(vec![source.clone(), source]), &dest).unwrap();
    assert_eq!(batch.inputs.len(), 2);
    for (input, path) in batch.inputs.iter().zip(batch.paths.iter()) {
        assert_eq!(input, path.to_str().unwrap());
    }
}

#[cfg(windows)]
#[test]
#[ignore = "requires local Codex; isolated CLI Home, no model submission"]
fn codex_accepts_screen_capture_as_an_image_in_conpty() -> anyhow::Result<()> {
    use crate::terminal::{Runtime, Session};
    use std::time::{Duration, Instant};
    let tmp = tempfile::tempdir()?;
    let cwd = tmp.path().join("project");
    let home = tmp.path().join(".codex");
    fs::create_dir(&cwd)?;
    fs::create_dir(&home)?;
    fs::write(
        home.join("config.toml"),
        format!(
            r#"
model = "gpt-5.4"
model_provider = "synthetic"
check_for_update_on_startup = false
[model_providers.synthetic]
name = "Local test"
base_url = "http://127.0.0.1:9/v1"
env_key = "CLI_MANAGER_PASTE_TEST"
requires_openai_auth = false
wire_api = "responses"
[features]
api_key_model_discovery = false
[projects.'{}']
trust_level = "trusted"
"#,
            cwd.display()
        ),
    )?;
    let runtime = Runtime {
        wsl: false,
        cmd_init: false,
        home: Some(tmp.path().to_owned()),
        lang: Language::English,
        custom_shell: None,
        agent_key: None,
        connections: Default::default(),
        history: 1000,
        status: None,
    };
    let (session, _) = Session::spawn_project(
        &cwd,
        Tool::Codex,
        None,
        "",
        r#"{"CLI_MANAGER_PASTE_TEST":"qa-only"}"#,
        runtime,
    )?;
    let until = Instant::now() + Duration::from_secs(30);
    let wait = |needle: &str| {
        while !session.done() && Instant::now() < until && !session.text().contains(needle) {
            std::thread::sleep(Duration::from_millis(80));
        }
        assert!(session.text().contains(needle), "{}", session.text());
    };
    wait("gpt-5.4 default");
    // Codex 在初始化阶段已经绘制状态行，但此时只会插入纯文字。
    std::thread::sleep(Duration::from_secs(7));
    let dest = Destination::new(Tool::Codex, true).unwrap();
    let batch = images::convert(contents(screenshot(), PasteKind::Normal).unwrap(), &dest).unwrap();
    let raw = &batch.inputs[0];
    assert!(session.input(keys::paste(raw, session.mode())));
    wait("[Image #1]");
    let spaced = tmp.path().join("图 片.png");
    fs::copy(raw, &spaced)?;
    let value = dest.format(std::slice::from_ref(&spaced)).unwrap();
    assert!(session.input(keys::paste(&value, session.mode())));
    wait("[Image #2]");
    let multi = images::convert(Content::Paths(vec![spaced; 2]), &dest).unwrap();
    for input in multi.inputs {
        std::thread::sleep(CODEX_IMAGE_INTERVAL);
        assert!(session.input(keys::paste(&input, session.mode())));
    }
    wait("[Image #4]");
    assert!(!session.text().contains("cli-manager-clipboard-"));
    for _ in 0..3 {
        session.input(vec![3]);
        std::thread::sleep(Duration::from_millis(120));
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn image_paths_follow_the_session_into_its_distribution() {
    crate::wsl::mounts::fixture();
    let place = crate::wsl::Place {
        distro: Some("Debian".into()),
        dir: "/srv/app".into(),
    };
    let image = [PathBuf::from(r"C:\Temp\a b.png")];
    for (tool, text) in [
        (Tool::Codex, "/mnt/c/Temp/a b.png"),
        (Tool::Claude, "'/mnt/c/Temp/a b.png'"),
        (Tool::Agy, "'/mnt/c/Temp/a b.png'"),
    ] {
        let dest = Destination::new(tool, true)
            .unwrap()
            .inside(Some(place.clone()));
        let value = dest.format(&image).unwrap();
        assert!(value.contains(text), "{value}");
    }
}
