//! Shell actions behind an app's right-click menu: reveal the shortcut, launch
//! it elevated, open its Settings page, or hand its uninstaller to Windows.

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};

use windows::core::HSTRING;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use winreg::enums::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
};
use winreg::RegKey;

use rostod_core::apps::{AppEntry, Target};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

/// Display name (normalised) to the command that removes that app.
pub type Uninstallers = HashMap<String, String>;

/// Read the registry's uninstall entries off the UI thread.
pub fn spawn_uninstall_scan() -> Receiver<Uninstallers> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(scan());
    });
    rx
}

fn scan() -> Uninstallers {
    let mut found = Uninstallers::new();
    for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let root = RegKey::predef(hive);
        for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            let Ok(list) = root.open_subkey_with_flags(UNINSTALL_KEY, KEY_READ | view) else {
                continue;
            };
            for entry in list.enum_keys().flatten() {
                let Ok(key) = list.open_subkey_with_flags(&entry, KEY_READ | view) else {
                    continue;
                };
                // Updaters and redistributables hide themselves from Add/Remove.
                if key.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1 {
                    continue;
                }
                let display: String = key.get_value("DisplayName").unwrap_or_default();
                if display.trim().is_empty() {
                    continue;
                }
                // The interactive uninstaller, as Start's own Uninstall uses:
                // it asks before removing anything.
                let plain: String = key.get_value("UninstallString").unwrap_or_default();
                let quiet: String = key.get_value("QuietUninstallString").unwrap_or_default();
                let command = if plain.trim().is_empty() {
                    quiet
                } else {
                    plain
                };
                if command.trim().is_empty() {
                    continue;
                }
                found.entry(normalize(&display)).or_insert(command);
            }
        }
    }
    found
}

/// The uninstaller for `name`: an exact display name first, then the shortest
/// entry that carries every word of the name as a whole word. Publishers
/// prefix their names and version words land in the middle of them, so
/// "Visual Studio Insiders" has to find "Microsoft Visual Studio 2022
/// Insiders"; a word the entry does not have still rules it out, so "Git"
/// never matches "GitHub Desktop".
pub fn uninstaller<'a>(found: &'a Uninstallers, name: &str) -> Option<&'a String> {
    let target = normalize(name);
    if target.is_empty() {
        return None;
    }
    if let Some(command) = found.get(&target) {
        return Some(command);
    }
    let words: Vec<&str> = target.split(' ').collect();
    found
        .iter()
        .filter(|(display, _)| {
            let entry: Vec<&str> = display.split(' ').collect();
            words.iter().all(|word| entry.contains(word))
        })
        .min_by_key(|(display, _)| display.len())
        .map(|(_, command)| command)
}

/// Whether the menu should offer Uninstall at all, as Start itself decides.
pub fn uninstallable(entry: &AppEntry, found: &Uninstallers) -> bool {
    matches!(entry.target, Target::Aumid(_)) || uninstaller(found, &entry.name).is_some()
}

fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut spaced = true;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
            spaced = false;
        } else if !spaced {
            out.push(' ');
            spaced = true;
        }
    }
    out.trim_end().to_string()
}

fn package_family(aumid: &str) -> &str {
    aumid.split('!').next().unwrap_or(aumid)
}

/// Open an app through the shell: a shortcut resolves its own target, and an
/// AUMID opens from `shell:AppsFolder`. Unlike handing the path to a spawned
/// `explorer.exe`, this reports whether Windows took the request, so a click
/// that opens nothing can say why rather than close the panel in silence.
pub fn launch(entry: &AppEntry) -> Result<(), String> {
    let verb = HSTRING::from("open");
    let file = HSTRING::from(entry.parsing_name());

    // The return value is a legacy HINSTANCE: above 32 is a success, anything
    // else is one of the shell's SE_ERR_* codes.
    let result = unsafe { ShellExecuteW(None, &verb, &file, None, None, SW_SHOWNORMAL) };
    let code = result.0 as isize;
    if code > 32 {
        return Ok(());
    }
    Err(format!(
        "Windows could not open {}: {} ({code}).",
        entry.name,
        shell_error(code)
    ))
}

fn shell_error(code: isize) -> &'static str {
    match code {
        0 => "out of memory",
        2 | 3 => "its files are missing",
        5 => "access was refused",
        31 => "nothing is registered to open it",
        32 => "a required DLL is missing",
        _ => "the shell refused",
    }
}

/// Open the Start Menu folder holding the shortcut, with it selected.
pub fn open_location(entry: &AppEntry) -> bool {
    let Target::Shortcut(path) = &entry.target else {
        return false;
    };
    run("explorer.exe", &[format!("/select,{}", path.display())])
}

/// Launch the shortcut through the elevated shell; Windows shows the UAC prompt.
pub fn run_as_admin(entry: &AppEntry) -> bool {
    let Target::Shortcut(path) = &entry.target else {
        return false;
    };
    let script = format!(
        "Start-Process -FilePath '{}' -Verb RunAs",
        path.display().to_string().replace('\'', "''")
    );
    powershell(&script)
}

/// Settings > Apps > Installed apps, which is where Start's "App settings" goes.
pub fn app_settings() -> bool {
    run("explorer.exe", &["ms-settings:appsfeatures".to_string()])
}

/// Hand the app's own uninstaller, or its package, to Windows.
pub fn uninstall(entry: &AppEntry, found: &Uninstallers) -> bool {
    if let Target::Aumid(aumid) = &entry.target {
        let script = format!(
            "Get-AppxPackage -PackageFamilyName '{}' | Remove-AppxPackage",
            package_family(aumid).replace('\'', "''")
        );
        return powershell(&script);
    }
    let Some(command) = uninstaller(found, &entry.name) else {
        return false;
    };
    // An uninstall string is a whole command line, so cmd parses it for us.
    run("cmd.exe", &["/C".to_string(), command.clone()])
}

/// Run a PowerShell snippet without a console flashing up.
fn powershell(script: &str) -> bool {
    run(
        "powershell.exe",
        &[
            "-NoProfile".to_string(),
            "-WindowStyle".to_string(),
            "Hidden".to_string(),
            "-Command".to_string(),
            script.to_string(),
        ],
    )
}

fn run(program: &str, args: &[String]) -> bool {
    // Every caller names a System32 tool; resolve it so a planted executable
    // beside Rostod is never picked up by CreateProcess.
    Command::new(rostod_core::sys::system32(program))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(entries: &[(&str, &str)]) -> Uninstallers {
        entries
            .iter()
            .map(|(name, command)| (normalize(name), command.to_string()))
            .collect()
    }

    #[test]
    fn an_exact_display_name_wins() {
        let found = map(&[
            ("Visual Studio Code", "code-uninstall"),
            ("Visual Studio", "vs-uninstall"),
        ]);
        assert_eq!(
            uninstaller(&found, "Visual Studio Code").map(String::as_str),
            Some("code-uninstall")
        );
    }

    #[test]
    fn a_publisher_prefix_still_matches() {
        let found = map(&[("Microsoft Visual Studio Code", "code-uninstall")]);
        assert_eq!(
            uninstaller(&found, "Visual Studio Code").map(String::as_str),
            Some("code-uninstall")
        );
    }

    #[test]
    fn a_version_word_in_the_middle_is_tolerated() {
        let found = map(&[("Microsoft Visual Studio 2022 Insiders", "vs-uninstall")]);

        assert_eq!(
            uninstaller(&found, "Visual Studio Insiders").map(String::as_str),
            Some("vs-uninstall")
        );
    }

    #[test]
    fn a_word_the_entry_does_not_have_rules_it_out() {
        let found = map(&[("Microsoft Visual Studio Insiders", "vs-uninstall")]);

        // "Blend" names a tool inside Visual Studio, not the suite itself.
        assert_eq!(
            uninstaller(&found, "Blend for Visual Studio Insiders"),
            None
        );
    }

    #[test]
    fn matching_is_on_whole_words() {
        let found = map(&[("GitHub Desktop", "gh-uninstall")]);
        assert_eq!(uninstaller(&found, "Git"), None);
        assert_eq!(uninstaller(&found, ""), None);
        assert_eq!(normalize("  Microsoft  Edge™ "), "microsoft edge");
    }

    #[test]
    fn the_shortest_candidate_is_preferred() {
        let found = map(&[("Acme Tools Suite 2024", "suite"), ("Acme Tools", "tools")]);
        assert_eq!(
            uninstaller(&found, "Acme Tools").map(String::as_str),
            Some("tools")
        );
    }
}
