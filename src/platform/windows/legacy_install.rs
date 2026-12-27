//! Read-only discovery of a legacy CLI-Manager installation and its custom data root.

use std::{
    fs,
    path::{Path, PathBuf},
};

#[cfg(windows)]
type RegistryQueryValue = unsafe extern "system" fn(
    windows_sys::Win32::System::Registry::HKEY,
    *const u16,
    *const u32,
    *mut u32,
    *mut u8,
    *mut u32,
) -> u32;

const UNINSTALL_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const MAX_INSTALLS: u32 = 1024;
const DATA_ROOT_FILE: &str = "data-root.json";
const DB_FILE: &str = "cli-manager.db";
const MAX_POINTER_BYTES: u64 = 64 * 1024;

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DataRootPointer {
    #[serde(default = "pointer_version")]
    version: u32,
    #[serde(default)]
    custom_data_dir: Option<String>,
}

fn pointer_version() -> u32 {
    1
}

/// Locate a verified legacy database from the installed app's custom data-root pointer.
/// Returns the install directory separately so callers may still offer manual selection
/// when an installation exists but its data pointer is absent or unusable.
pub(crate) fn discover() -> (Option<PathBuf>, Option<PathBuf>) {
    let installs = install_directories();
    let Some(first) = installs.first().cloned() else {
        return (None, None);
    };
    for install in &installs {
        if let Some(directory) = custom_data_directory(install) {
            return (Some(install.clone()), Some(directory));
        }
    }
    (Some(first), None)
}

fn install_directories() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::{
            HKEY_CURRENT_USER, KEY_READ, REG_SZ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW,
            RegQueryValueExW,
        };

        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
        let base_name = wide(UNINSTALL_PATH);
        let mut base = std::ptr::null_mut();
        // SAFETY: base_name is NUL-terminated and base is a valid output pointer.
        if unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                base_name.as_ptr(),
                0,
                KEY_READ,
                &mut base,
            )
        } != 0
        {
            return directories;
        }
        for index in 0..MAX_INSTALLS {
            let mut name = [0u16; 512];
            let mut name_len = name.len() as u32;
            // SAFETY: name points to writable UTF-16 capacity, and base is a valid open key.
            let status = unsafe {
                RegEnumKeyExW(
                    base,
                    index,
                    name.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if status != 0 {
                break;
            }
            let subkey = String::from_utf16(&name[..name_len as usize]).ok();
            let Some(subkey) = subkey else { continue };
            let full_key = wide(&format!(r"{UNINSTALL_PATH}\{subkey}"));
            let mut key = std::ptr::null_mut();
            // SAFETY: full_key is NUL-terminated and key is a valid output pointer.
            if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, full_key.as_ptr(), 0, KEY_READ, &mut key) }
                != 0
            {
                continue;
            }
            let Some(display_name) =
                registry_string(key, &wide("DisplayName"), REG_SZ, RegQueryValueExW)
            else {
                // SAFETY: key was opened successfully above.
                unsafe { RegCloseKey(key) };
                continue;
            };
            if !display_name.to_ascii_lowercase().contains("cli-manager") {
                // SAFETY: key was opened successfully above.
                unsafe { RegCloseKey(key) };
                continue;
            }
            if let Some(location) =
                registry_string(key, &wide("InstallLocation"), REG_SZ, RegQueryValueExW)
            {
                let path = PathBuf::from(location.trim());
                if valid_install_directory(&path) {
                    directories.push(path);
                }
            }
            // SAFETY: key was opened successfully above.
            unsafe { RegCloseKey(key) };
        }
        // SAFETY: base was opened successfully above.
        unsafe { RegCloseKey(base) };
    }
    directories
}

#[cfg(windows)]
fn registry_string(
    key: windows_sys::Win32::System::Registry::HKEY,
    name: &[u16],
    string_type: u32,
    query: RegistryQueryValue,
) -> Option<String> {
    let mut kind = 0u32;
    let mut bytes = 0u32;
    // SAFETY: name is NUL-terminated; first query only requests type and byte length.
    let status = unsafe {
        query(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            std::ptr::null_mut(),
            &mut bytes,
        )
    };
    if status != 0
        || kind != string_type
        || !(2..=32 * 1024).contains(&bytes)
        || !bytes.is_multiple_of(2)
    {
        return None;
    }
    let mut buffer = vec![0u16; (bytes / 2) as usize];
    // SAFETY: buffer is writable for bytes bytes and key/name are valid.
    let status = unsafe {
        query(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 || kind != string_type {
        return None;
    }
    let end = buffer.iter().position(|unit| *unit == 0)?;
    String::from_utf16(&buffer[..end]).ok()
}

fn valid_install_directory(path: &Path) -> bool {
    if !crate::local_fs::local_path(path) {
        return false;
    }
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    if !metadata.is_dir() || crate::files::is_link(&metadata) {
        return false;
    }
    let executable = path.join("cli-manager.exe");
    fs::symlink_metadata(executable)
        .is_ok_and(|metadata| metadata.is_file() && !crate::files::is_link(&metadata))
}

fn custom_data_directory(install_dir: &Path) -> Option<PathBuf> {
    let pointer = legacy_pointer_candidates(install_dir)
        .into_iter()
        .find_map(|path| {
            let metadata = fs::symlink_metadata(&path).ok()?;
            (metadata.is_file()
                && !crate::files::is_link(&metadata)
                && metadata.len() <= MAX_POINTER_BYTES)
                .then_some(path)
        })?;
    let bytes = fs::read(pointer).ok()?;
    let directory = parse_data_root(&bytes)?;

    if !crate::local_fs::local_path(&directory) {
        return None;
    }
    let dir_metadata = crate::local_fs::local_drive_metadata(&directory)?;
    let db = directory.join(DB_FILE);
    let db_metadata = crate::local_fs::local_drive_metadata(&db)?;
    (dir_metadata.is_dir()
        && !crate::files::is_link(&fs::symlink_metadata(&directory).ok()?)
        && db_metadata.is_file()
        && !crate::files::is_link(&fs::symlink_metadata(&db).ok()?)
        && db_metadata.len() <= 2 * 1024 * 1024 * 1024)
        .then_some(directory)
}

fn parse_data_root(bytes: &[u8]) -> Option<PathBuf> {
    let pointer: DataRootPointer = serde_json::from_slice(bytes).ok()?;
    if pointer.version != 1 {
        return None;
    }
    let raw = pointer.custom_data_dir?.trim().to_owned();
    if raw.is_empty() {
        return None;
    }
    Some(PathBuf::from(raw))
}

fn legacy_pointer_candidates(install_dir: &Path) -> Vec<PathBuf> {
    let mut paths = vec![install_dir.join(DATA_ROOT_FILE)];
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        paths.push(
            PathBuf::from(local_app_data)
                .join("com.cli-manager.app")
                .join(DATA_ROOT_FILE),
        );
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_data_pointer_has_portable_and_installed_locations() {
        let install_dir = Path::new(r"C:\Apps\CLI-Manager");
        let candidates = legacy_pointer_candidates(install_dir);
        assert_eq!(candidates[0], install_dir.join(DATA_ROOT_FILE));
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            assert!(
                candidates.contains(
                    &PathBuf::from(local_app_data)
                        .join("com.cli-manager.app")
                        .join(DATA_ROOT_FILE)
                )
            );
        }
    }

    #[test]
    fn data_root_pointer_deserializes_supported_version_and_custom_directory() {
        let parsed = parse_data_root(br#"{"version":1,"customDataDir":"C:\\legacy-data"}"#);
        assert_eq!(parsed, Some(PathBuf::from(r"C:\legacy-data")));
        assert!(parse_data_root(br#"{"version":2,"customDataDir":"C:\\legacy-data"}"#).is_none());
        assert!(parse_data_root(br#"{"version":1,"customDataDir":"  "}"#).is_none());
    }
}
