pub(crate) mod credentials;
pub(crate) mod file_clipboard;
pub(crate) mod online;
pub(crate) mod paths;
pub(crate) mod resources;
pub(crate) mod shell;

pub(crate) mod legacy_install;

use crate::model::Language;
use std::{os::windows::process::CommandExt, path::PathBuf, process::Command};

pub(super) fn hidden_command(binary: PathBuf) -> Command {
    let mut command = Command::new(binary);
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command
}

pub(crate) fn system_language() -> Language {
    // SAFETY: no arguments; Windows returns the current user's UI LANGID.
    let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    if id & 0x3ff == 4 {
        Language::Chinese
    } else {
        Language::English
    }
}
