//! Where Rostod keeps its data.
//!
//! The folders are asked of the shell rather than read from `%APPDATA%`-style
//! variables, so a redirected profile, a roamed one or a Start menu moved
//! elsewhere is followed the way Windows means it to be. The environment is
//! only a fallback for the rare case the shell cannot answer.

use std::path::{Path, PathBuf};

use windows::core::{GUID, PWSTR};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_LocalAppData, FOLDERID_ProgramFiles,
    FOLDERID_ProgramFilesX64, FOLDERID_Programs, FOLDERID_RoamingAppData, SHGetKnownFolderPath,
    KF_FLAG_DEFAULT,
};

/// Rostod's roaming folder: the settings file and the icon its Start entry
/// points at, which should follow the user between machines.
///
/// A development build gets a profile of its own, so running one can never
/// rewrite the settings of the copy the user actually runs.
pub fn roaming_dir() -> Option<PathBuf> {
    profile_dir(&FOLDERID_RoamingAppData, "APPDATA")
}

/// Rostod's local folder: caches, which must not roam.
pub fn local_dir() -> Option<PathBuf> {
    profile_dir(&FOLDERID_LocalAppData, "LOCALAPPDATA")
}

/// One of the shell's app data folders, under Rostod's own subfolder, and
/// under `dev` when this is a debug build.
fn profile_dir(id: &GUID, env: &str) -> Option<PathBuf> {
    let base = known_folder(id).or_else(|| std::env::var_os(env).map(PathBuf::from))?;
    let rostod = base.join("Rostod");
    Some(if cfg!(debug_assertions) {
        rostod.join("dev")
    } else {
        rostod
    })
}

/// The per-user Start menu's `Programs` folder.
pub fn start_menu_programs() -> Option<PathBuf> {
    known_folder(&FOLDERID_Programs).or_else(|| {
        std::env::var_os("APPDATA")
            .map(|base| PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs"))
    })
}

/// The all-users Start menu's `Programs` folder.
pub fn common_start_menu_programs() -> Option<PathBuf> {
    known_folder(&FOLDERID_CommonPrograms).or_else(|| {
        std::env::var_os("PROGRAMDATA")
            .map(|base| PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs"))
    })
}

/// Whether `exe` is the installed copy under Program Files, rather than a
/// development or portable build that has to make its own Start entry.
pub fn in_program_files(exe: &Path) -> bool {
    [&FOLDERID_ProgramFilesX64, &FOLDERID_ProgramFiles]
        .into_iter()
        .filter_map(known_folder)
        .any(|root| exe.starts_with(&root))
}

/// One known folder, or `None` when the shell refuses.
fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let wide: PWSTR = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = wide.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(wide.as_ptr() as *const _));
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_reports_the_folders_rostod_uses() {
        let roaming = roaming_dir().expect("a roaming app data folder");
        let local = local_dir().expect("a local app data folder");
        assert!(roaming.is_absolute() && local.is_absolute());
        // A debug build keeps its own profile: a test run or a development
        // build must not sit in the signed-in user's real settings folder.
        let expected = if cfg!(debug_assertions) {
            "dev"
        } else {
            "Rostod"
        };
        assert_eq!(roaming.file_name().unwrap(), expected);
        assert_eq!(local.file_name().unwrap(), expected);
        assert!(start_menu_programs().is_some());
        assert!(common_start_menu_programs().is_some());
    }

    #[test]
    fn an_installed_copy_is_recognised_by_its_own_program_files() {
        let Some(program_files) = known_folder(&FOLDERID_ProgramFilesX64) else {
            return;
        };
        assert!(in_program_files(&program_files.join("Rostod")));
        assert!(!in_program_files(&std::env::temp_dir()));
    }
}
