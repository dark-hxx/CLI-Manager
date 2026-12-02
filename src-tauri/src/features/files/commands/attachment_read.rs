use std::fs;
use std::path::{Component, Path};

use super::{
    get_existing_attachment_dir, is_symlink_or_reparse, read_validated_image_payload,
    ImageFilePayload,
};

// 校验附件单段文件名，拒绝路径分隔符、父级片段、控制字符与尾部点号。
pub(super) fn validate_attachment_file_name(file_name: &str) -> Result<(), String> {
    if file_name.is_empty()
        || file_name.trim() != file_name
        || file_name.len() > 255
        || file_name.ends_with('.')
        || file_name.contains('/')
        || file_name.contains('\\')
        || file_name.contains("..")
        || file_name.chars().any(|ch| ch == '\0' || ch.is_control())
    {
        return Err("invalid_attachment_name".into());
    }
    let mut components = Path::new(file_name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err("invalid_attachment_name".into()),
    }
}

// 解析并校验受管附件目录内的目标图片文件，不隐式创建缺失目录。
pub(super) fn read_attachment_image_from_data_dir(
    data_dir: &Path,
    file_name: &str,
) -> Result<ImageFilePayload, String> {
    validate_attachment_file_name(file_name)?;
    let Some(attachments_dir) = get_existing_attachment_dir(data_dir)? else {
        return Err("attachment_not_found".into());
    };
    let canonical_attachments_dir = attachments_dir
        .canonicalize()
        .map_err(|err| format!("path_canonicalize_failed: {err}"))?;
    let target = canonical_attachments_dir.join(file_name);
    let metadata = match fs::symlink_metadata(&target) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err("attachment_not_found".into());
        }
        Err(err) => return Err(format!("metadata_failed: {err}")),
    };
    if is_symlink_or_reparse(&metadata) {
        return Err("path_is_symlink".into());
    }
    let canonical_target = target
        .canonicalize()
        .map_err(|err| format!("path_canonicalize_failed: {err}"))?;
    if canonical_target.parent() != Some(canonical_attachments_dir.as_path()) {
        return Err("path_escapes_root".into());
    }
    read_validated_image_payload(&canonical_target)
}
