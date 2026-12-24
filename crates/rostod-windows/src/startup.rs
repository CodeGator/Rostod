//! Start-at-login through the per-user Run key.

use std::path::Path;

use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Rostod";

/// The command line in the Run key, if there is one.
pub fn command() -> Option<String> {
    let run = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .ok()?;
    run.get_value::<String, _>(VALUE)
        .ok()
        .filter(|text| !text.trim().is_empty())
}

/// Whether the entry starts this very executable; it may name an old copy
/// after Rostod has been moved.
pub fn current() -> bool {
    let (Some(command), Ok(exe)) = (command(), std::env::current_exe()) else {
        return false;
    };
    points_at(&command, &exe)
}

/// Add or remove the sign-in entry for the running copy of Rostod.
pub fn set(on: bool) -> std::io::Result<()> {
    // A build made from a `target` folder is a development binary, and a debug
    // one is a console binary: an entry pointing at it opens that console at
    // every sign-in, and the tray keeps it open for the whole session. Only a
    // build the user actually runs belongs in the Run key.
    if on && crate::paths::development_copy() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "this build runs from a target folder and would open a console window at sign-in; \
             use the installed or portable copy",
        ));
    }
    let run =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_WRITE)?;
    if on {
        let exe = std::env::current_exe()?;
        run.set_value(VALUE, &format!("\"{}\"", exe.display()))
    } else if command().is_some() {
        run.delete_value(VALUE)
    } else {
        Ok(())
    }
}

/// Remove a sign-in entry that names some other executable.
///
/// The entry always names the copy that wrote it, so one naming anything else
/// is dead: an install that moved, a portable copy that was deleted, or a
/// development build that wrote it before it was kept out of the key. Windows
/// would launch that other exe at every sign-in — and a console window with it,
/// if it is a debug build — so the copy the user runs clears it. A development
/// build leaves the key alone, exactly as it never writes it.
pub fn forget_stale() {
    if crate::paths::development_copy() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let entry = command();
    if !stale(entry.as_deref(), &exe) {
        return;
    }
    // Said, so that an entry that went missing is not a mystery.
    crate::log::note(
        "clearing a stale sign-in entry",
        &entry.as_deref().unwrap_or_default(),
    );
    if let Ok(run) =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_WRITE)
    {
        if let Err(why) = run.delete_value(VALUE) {
            crate::log::note("clearing a stale sign-in entry", &why);
        }
    }
}

/// Whether the entry exists but names another executable than this copy.
fn stale(command: Option<&str>, exe: &Path) -> bool {
    command.is_some_and(|command| !points_at(command, exe))
}

/// The executable named first on a command line.
fn executable_in(command: &str) -> Option<&str> {
    let text = command.trim();
    match text.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').map(|(path, _)| path),
        None => Some(text.split_once(' ').unwrap_or((text, "")).0),
    }
}

fn points_at(command: &str, exe: &Path) -> bool {
    let Some(named) = executable_in(command) else {
        return false;
    };
    named.eq_ignore_ascii_case(&exe.display().to_string()) || same_file(Path::new(named), exe)
}

/// Whether two paths are one file, however each is spelled: a `subst` drive, a junction, a short name or a `.\` in
/// the way. A path that cannot be resolved (the file is gone) is not the same as anything.
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a.as_os_str().eq_ignore_ascii_case(b.as_os_str()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quoted_command_names_its_executable() {
        let exe = Path::new(r"C:\Program Files\Rostod\rostod.exe");
        assert!(points_at(
            "\"C:\\Program Files\\Rostod\\rostod.exe\" --startup",
            exe
        ));
        assert!(points_at(
            "\"c:\\program files\\rostod\\ROSTOD.EXE\" --startup",
            exe
        ));
        assert!(!points_at("\"C:\\Elsewhere\\rostod.exe\" --startup", exe));
    }

    #[test]
    fn an_entry_for_another_copy_is_stale() {
        let exe = Path::new(r"C:\Program Files\Rostod\rostod.exe");
        assert!(!stale(None, exe));
        assert!(!stale(
            Some("\"C:\\Program Files\\Rostod\\rostod.exe\" --startup"),
            exe
        ));
        // What a development build used to leave behind: a console binary.
        assert!(stale(
            Some(r#""D:\Rostod\target\debug\rostod.exe" --startup"#),
            exe
        ));
    }

    #[test]
    fn another_spelling_of_the_same_file_is_not_stale() {
        let dir = std::env::temp_dir().join(format!("rostod-startup-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("rostod.exe");
        std::fs::write(&exe, b"x").unwrap();
        let roundabout = dir.join(".").join("ROSTOD.EXE");
        let command = format!("\"{}\" --startup", roundabout.display());
        assert!(points_at(&command, &exe));
        assert!(!stale(Some(&command), &exe));
        // Another file is still another file.
        std::fs::write(dir.join("other.exe"), b"x").unwrap();
        let other = format!("\"{}\"", dir.join("other.exe").display());
        assert!(stale(Some(&other), &exe));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bare_command_names_its_executable() {
        let exe = Path::new(r"C:\Rostod\rostod.exe");
        assert!(points_at("C:\\Rostod\\rostod.exe --startup", exe));
        assert!(points_at("C:\\Rostod\\rostod.exe", exe));
        assert!(!points_at("", exe));
    }
}
