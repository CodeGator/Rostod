//! Import the Windows Start menu's pinned list.
//!
//! Windows 11 keeps the pins in `start2.bin`, an encrypted blob, and offers no
//! API to read them. `Export-StartLayout` does hand back the same list as
//! plain JSON, so that is what we parse. The import is one-way: Start's file is
//! rewritten by the shell on exit, so writing to it is not safe.

use std::os::windows::process::CommandExt;
use std::process::Command;

use rostod_core::apps::AppEntry;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// One pin as Windows records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinEntry {
    /// A shortcut on the Start Menu, with `%VARS%` still unexpanded.
    Link(String),
    /// A packaged app's AUMID.
    Aumid(String),
    /// A shell app id such as `Microsoft.VisualStudioCode`.
    AppId(String),
}

/// Ask Windows for the current pinned list, or say why it could not be read.
pub fn export_layout() -> Result<Vec<PinEntry>, String> {
    // Unique per process, and handed over through the environment rather than
    // spliced into the command text: a fixed name invites interference and a
    // quoted path lets PowerShell evaluate `$(...)` inside it.
    let path =
        std::env::temp_dir().join(format!("rostod-start-layout-{}.json", std::process::id()));
    let output = Command::new(rostod_core::sys::powershell())
        .env("ROSTOD_LAYOUT", &path)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Export-StartLayout -Path $env:ROSTOD_LAYOUT",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("PowerShell could not start: {error}"))?;

    let text = std::fs::read_to_string(&path).ok();
    let _ = std::fs::remove_file(&path);
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let reason = stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("Export-StartLayout failed.");
        return Err(reason.to_string());
    }

    let text = text.ok_or("Windows did not write a Start layout file.")?;
    let entries = parse(&text);
    if entries.is_empty() {
        return Err("The Start layout lists no pinned apps.".to_string());
    }
    Ok(entries)
}

/// Pull the pins out of an `Export-StartLayout` file, in Start's order.
pub fn parse(json: &str) -> Vec<PinEntry> {
    const FIELDS: [&str; 3] = ["desktopAppLink", "packagedAppId", "desktopAppId"];
    let mut entries = Vec::new();
    let mut at = 0;

    while at < json.len() {
        let next = FIELDS
            .iter()
            .filter_map(|field| {
                let needle = format!("\"{field}\"");
                json[at..]
                    .find(&needle)
                    .map(|offset| (at + offset, *field, needle.len()))
            })
            .min_by_key(|(offset, ..)| *offset);

        let Some((field_at, field, needle_len)) = next else {
            break;
        };

        let after_key = &json[field_at + needle_len..];
        let Some(colon) = after_key.find(':') else {
            break;
        };
        let after_colon = after_key[colon + 1..].trim_start();
        let Some(quoted) = after_colon.strip_prefix('"') else {
            at = field_at + needle_len;
            continue;
        };
        let (value, used) = read_string(quoted);
        at = json.len() - quoted.len() + used;

        if value.is_empty() {
            continue;
        }
        entries.push(match field {
            "desktopAppLink" => PinEntry::Link(value),
            "packagedAppId" => PinEntry::Aumid(value),
            _ => PinEntry::AppId(value),
        });
    }

    entries
}

/// Read a JSON string body (the opening quote already consumed) and report how
/// many bytes it used, including the closing quote.
fn read_string(text: &str) -> (String, usize) {
    let mut out = String::new();
    let mut chars = text.char_indices();

    while let Some((index, ch)) = chars.next() {
        match ch {
            '"' => return (out, index + 1),
            '\\' => {
                let Some((_, escaped)) = chars.next() else {
                    break;
                };
                match escaped {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'u' => {
                        let hex: String = chars.by_ref().take(4).map(|(_, c)| c).collect();
                        let code = u32::from_str_radix(&hex, 16).unwrap_or(0xFFFD);
                        out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                    }
                    other => out.push(other),
                }
            }
            other => out.push(other),
        }
    }

    (out, text.len())
}

/// Map Start's entries onto the keys Rostod pins, keeping Start's order and
/// dropping anything we don't list (or can't resolve).
pub fn match_entries(entries: &[PinEntry], apps: &[AppEntry]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();

    for entry in entries {
        let wanted = match entry {
            PinEntry::Link(path) => expand_env(path),
            PinEntry::Aumid(id) | PinEntry::AppId(id) => format!("apps:{id}"),
        };
        let mut app = apps
            .iter()
            .find(|app| app.key.eq_ignore_ascii_case(&wanted));
        if app.is_none() {
            // Start can hold a pin to a shortcut that an app update has since
            // replaced with one inside a subfolder, so accept the same name.
            if let PinEntry::Link(_) = entry {
                let stem = std::path::Path::new(&wanted)
                    .file_stem()
                    .and_then(|stem| stem.to_str());
                app = stem
                    .and_then(|stem| apps.iter().find(|app| app.name.eq_ignore_ascii_case(stem)));
            }
        }
        let Some(app) = app else {
            continue;
        };
        if !keys.iter().any(|key| key.eq_ignore_ascii_case(&app.key)) {
            keys.push(app.key.clone());
        }
    }

    keys
}

/// Expand `%APPDATA%`-style variables; unknown names are left as they are.
fn expand_env(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut rest = path;

    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        match std::env::var(name) {
            Ok(value) => out.push_str(&value),
            Err(_) => {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rostod_core::apps::Target;
    use std::path::PathBuf;

    fn app(name: &str, key: &str) -> AppEntry {
        AppEntry {
            name: name.to_string(),
            name_lower: name.to_lowercase(),
            key: key.to_string(),
            folder: None,
            target: Target::Shortcut(PathBuf::from(key)),
        }
    }

    #[test]
    fn an_export_is_read_in_start_order() {
        let json = r#"{"pinnedList":[{"desktopAppLink":"%APPDATA%\\Microsoft\\Windows\\Start Menu\\Programs\\A.lnk"},{"packagedAppId":"Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"},{"desktopAppId":"Microsoft.VisualStudioCode"}]}"#;
        assert_eq!(
            parse(json),
            vec![
                PinEntry::Link(
                    r"%APPDATA%\Microsoft\Windows\Start Menu\Programs\A.lnk".to_string()
                ),
                PinEntry::Aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_string()),
                PinEntry::AppId("Microsoft.VisualStudioCode".to_string()),
            ]
        );
    }

    #[test]
    fn escaped_names_survive_the_round_trip() {
        let json = r#"{"desktopAppLink":"C:\\Start Menu\\Caf\u00e9 \u2014 Test.lnk"}"#;
        assert_eq!(
            parse(json),
            vec![PinEntry::Link(
                "C:\\Start Menu\\Café — Test.lnk".to_string()
            )]
        );
    }

    #[test]
    fn unknown_variables_are_left_alone() {
        assert_eq!(expand_env(r"%ROSTOD_NOPE%\x.lnk"), r"%ROSTOD_NOPE%\x.lnk");
    }

    #[test]
    fn a_stale_shortcut_path_falls_back_to_its_name() {
        let apps = vec![app("Ollama", r"C:\Programs\Ollama\Ollama.lnk")];
        let entries = vec![PinEntry::Link(r"C:\Programs\Ollama.lnk".to_string())];
        assert_eq!(
            match_entries(&entries, &apps),
            vec![r"C:\Programs\Ollama\Ollama.lnk"]
        );
    }

    #[test]
    fn entries_map_to_shortcut_and_aumid_keys() {
        let profile = std::env::var("USERPROFILE").unwrap();
        let code = format!(
            "{profile}\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Visual Studio Code\\Visual Studio Code.lnk"
        );
        let apps = vec![
            app("Visual Studio Code", &code),
            app(
                "Calculator",
                "apps:Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            ),
        ];
        let link = "%USERPROFILE%\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Visual Studio Code\\Visual Studio Code.lnk";
        let entries = vec![
            PinEntry::Aumid("microsoft.windowscalculator_8wekyb3d8bbwe!app".to_string()),
            PinEntry::Link(link.to_string()),
            // Not installed here, so it must drop out.
            PinEntry::Link(
                "%ALLUSERSPROFILE%\\Microsoft\\Windows\\Start Menu\\Programs\\Gone.lnk".to_string(),
            ),
        ];
        let keys = match_entries(&entries, &apps);
        assert_eq!(keys.len(), 2);
        assert_eq!(
            keys[0],
            "apps:Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
        );
        assert!(keys[1].starts_with(&profile));
        assert!(keys[1].ends_with("Visual Studio Code.lnk"));
    }
}
