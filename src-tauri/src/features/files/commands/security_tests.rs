use super::path_guards::{
    move_paths_ignore_case, path_components_equal, path_starts_with_components,
};
use super::*;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

#[test]
fn overwrite_move_rejects_the_same_source_without_deleting_it() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("root");
    fs::create_dir_all(&root).unwrap();
    let source = root.join("same.txt");
    fs::write(&source, "preserve me").unwrap();
    let root = root.canonicalize().unwrap();
    let source = source.canonicalize().unwrap();

    assert_eq!(
        move_path(&root, &source, &source, true).unwrap_err(),
        "source_equals_target"
    );
    assert_eq!(fs::read_to_string(source).unwrap(), "preserve me");
}

#[test]
// 验证写入目标检查拒绝指向已有文件的符号链接。
fn file_write_rejects_symlink_targets() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("root");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("real.txt"), "real").unwrap();
    let root = root.canonicalize().unwrap();
    let link = root.join("link.txt");

    #[cfg(unix)]
    if std::os::unix::fs::symlink(root.join("real.txt"), &link).is_err() {
        return;
    }
    #[cfg(target_os = "windows")]
    if std::os::windows::fs::symlink_file(root.join("real.txt"), &link).is_err() {
        return;
    }

    assert_eq!(
        ensure_target_safe_for_write(&root, &link).unwrap_err(),
        "path_is_symlink"
    );
}

#[test]
// 验证递归复制拒绝源目录中的符号链接。
fn copy_rejects_nested_symlink_sources() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("root");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("real.txt"), "real").unwrap();
    let root = root.canonicalize().unwrap();
    let link = root.join("src").join("link.txt");

    #[cfg(unix)]
    if std::os::unix::fs::symlink(root.join("real.txt"), &link).is_err() {
        return;
    }
    #[cfg(target_os = "windows")]
    if std::os::windows::fs::symlink_file(root.join("real.txt"), &link).is_err() {
        return;
    }

    let err = copy_path(&root, &root.join("src"), &root.join("dst")).unwrap_err();
    assert_eq!(err, "path_is_symlink");
}

#[test]
fn mutation_source_preserves_plain_paths_and_rejects_escape() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(root.join("nested/file.txt"), b"keep").unwrap();
    assert_eq!(resolve_mutation_source(&root, "").unwrap(), root);
    assert_eq!(
        resolve_mutation_source(&root, "nested/file.txt").unwrap(),
        root.join("nested/file.txt")
    );
    assert!(resolve_mutation_source(&root, "../outside").is_err());
}

#[test]
fn mutation_source_rejects_link_and_link_ancestor_without_touching_target() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::create_dir(root.join("real")).unwrap();
    fs::write(root.join("real/keep.txt"), b"keep").unwrap();
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(root.join("real"), root.join("link"));
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(root.join("real"), root.join("link"));
    if linked.is_err() {
        eprintln!("symlink test unavailable: OS denied link creation");
        return;
    }
    assert_eq!(
        resolve_mutation_source(&root, "link").unwrap_err(),
        "path_is_symlink"
    );
    assert_eq!(
        resolve_mutation_source(&root, "link/keep.txt").unwrap_err(),
        "path_is_symlink"
    );
    assert_eq!(fs::read(root.join("real/keep.txt")).unwrap(), b"keep");
}

#[test]
fn move_rejects_ancestor_target_without_removing_source() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::create_dir(root.join("nested")).unwrap();
    let source = root.join("nested/keep.txt");
    fs::write(&source, b"keep").unwrap();
    assert_eq!(
        move_path(&root, &source, &root.join("nested"), true).unwrap_err(),
        "target_contains_source"
    );
    assert_eq!(fs::read(&source).unwrap(), b"keep");
}

#[test]
fn move_path_comparison_respects_case_and_component_boundaries() {
    let source = Path::new("root/nested/keep.txt");
    let case_variant_parent = Path::new("root/NESTED");
    let similarly_prefixed_parent = Path::new("root/nested-other");

    assert!(path_starts_with_components(
        source,
        case_variant_parent,
        true
    ));
    assert!(!path_starts_with_components(
        source,
        case_variant_parent,
        false
    ));
    assert!(!path_starts_with_components(
        source,
        similarly_prefixed_parent,
        true
    ));
    assert!(path_components_equal(
        Path::new("root/nested"),
        case_variant_parent,
        true
    ));
    assert!(!path_components_equal(
        Path::new("root/nested"),
        case_variant_parent,
        false
    ));
}

#[test]
#[cfg(windows)]
fn move_rejects_case_variant_ancestor_target_without_removing_source() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::create_dir(root.join("nested")).unwrap();
    let source = root.join("nested/keep.txt");
    fs::write(&source, b"keep").unwrap();
    let case_variant_target = root.join("NESTED");

    assert_eq!(
        move_path(&root, &source, &case_variant_target, true).unwrap_err(),
        "target_contains_source"
    );
    assert!(source.exists());
    assert!(case_variant_target.is_dir());
    assert_eq!(fs::read(&source).unwrap(), b"keep");
}

#[test]
#[cfg(windows)]
fn wsl_unc_paths_keep_case_sensitive_move_comparison() {
    assert!(!move_paths_ignore_case(Path::new(
        r"\\wsl.localhost\Ubuntu\home\repo"
    )));
    assert!(!move_paths_ignore_case(Path::new(
        r"\\wsl$\Ubuntu\home\repo"
    )));
    assert!(!move_paths_ignore_case(Path::new(
        r"\\?\UNC\wsl.localhost\Ubuntu\home\repo"
    )));
    assert!(!move_paths_ignore_case(Path::new(
        r"\\?\UNC\wsl$\Ubuntu\home\repo"
    )));
    assert!(move_paths_ignore_case(Path::new(r"C:\repo")));
}

#[test]
fn file_read_attachment_reads_valid_image_and_rejects_traversal_or_non_image() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join(".cli-manager");
    fs::create_dir_all(&data_dir).unwrap();

    // Missing attachments dir must fail cleanly without creating the folder.
    assert_eq!(
        attachment_read::read_attachment_image_from_data_dir(&data_dir, "clipboard.png")
            .unwrap_err(),
        "attachment_not_found"
    );
    assert!(!data_dir.join("attachments").exists());

    let attachments_dir = ensure_attachment_dir(&data_dir).unwrap();
    let image_path = attachments_dir.join("clipboard.png");
    image::RgbImage::from_pixel(2, 2, image::Rgb([10, 20, 30]))
        .save(&image_path)
        .unwrap();
    fs::write(data_dir.join("secret.png"), b"secret").unwrap();
    fs::create_dir_all(attachments_dir.join("a")).unwrap();
    fs::write(attachments_dir.join("a").join("b.png"), b"nested").unwrap();
    fs::write(attachments_dir.join("notes.txt"), b"plain text").unwrap();

    let payload =
        attachment_read::read_attachment_image_from_data_dir(&data_dir, "clipboard.png").unwrap();
    assert_eq!(payload.mime_type, "image/png");
    assert_eq!(
        general_purpose::STANDARD
            .decode(&payload.data_base64)
            .unwrap(),
        fs::read(&image_path).unwrap()
    );
    assert_eq!(payload.size_bytes, fs::metadata(&image_path).unwrap().len());

    for invalid in [
        "../secret.png",
        "a/b.png",
        "a\\b.png",
        "..",
        ".",
        "",
        "clipboard.png.",
        " clipboard.png",
        "bad\0.png",
        "bad\n.png",
        "C:secret.png",
    ] {
        assert_eq!(
            attachment_read::read_attachment_image_from_data_dir(&data_dir, invalid).unwrap_err(),
            "invalid_attachment_name",
            "expected rejection for {invalid:?}"
        );
    }
    let long_name = format!("{}.png", "a".repeat(252));
    assert_eq!(
        attachment_read::read_attachment_image_from_data_dir(&data_dir, &long_name).unwrap_err(),
        "invalid_attachment_name"
    );

    assert_eq!(
        attachment_read::read_attachment_image_from_data_dir(&data_dir, "notes.txt").unwrap_err(),
        "unsupported_image"
    );
    assert_eq!(
        attachment_read::read_attachment_image_from_data_dir(&data_dir, "missing.png").unwrap_err(),
        "attachment_not_found"
    );
}

#[test]
fn file_read_attachment_rejects_symlink_escape() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join(".cli-manager");
    let attachments_dir = ensure_attachment_dir(&data_dir).unwrap();
    let outside = tmp.path().join("outside.png");
    image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3]))
        .save(&outside)
        .unwrap();
    let link = attachments_dir.join("escaped.png");

    #[cfg(unix)]
    if std::os::unix::fs::symlink(&outside, &link).is_err() {
        return;
    }
    #[cfg(target_os = "windows")]
    if std::os::windows::fs::symlink_file(&outside, &link).is_err() {
        return;
    }

    assert_eq!(
        attachment_read::read_attachment_image_from_data_dir(&data_dir, "escaped.png").unwrap_err(),
        "path_is_symlink"
    );
}
