//! Start-at-login through the per-user Run key.

use std::path::Path;

use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Rostod";
/// Tells the app to begin in the tray rather than showing the panel.
pub const STARTUP_ARG: &str = "--startup";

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
    let run = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_WRITE)?;
    if on {
        let exe = std::env::current_exe()?;
        run.set_value(VALUE, &format!("\"{}\" {STARTUP_ARG}", exe.display()))
    } else if command().is_some() {
        run.delete_value(VALUE)
    } else {
        Ok(())
    }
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
    named.eq_ignore_ascii_case(&exe.display().to_string())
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
        assert!(!points_at(
            "\"C:\\Elsewhere\\rostod.exe\" --startup",
            exe
        ));
    }

    #[test]
    fn a_bare_command_names_its_executable() {
        let exe = Path::new(r"C:\Rostod\rostod.exe");
        assert!(points_at("C:\\Rostod\\rostod.exe --startup", exe));
        assert!(points_at("C:\\Rostod\\rostod.exe", exe));
        assert!(!points_at("", exe));
    }
}
