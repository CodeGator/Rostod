//! App discovery and launching: Start Menu shortcuts plus Store (UWP) apps.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_DEPTH: usize = 6;

/// Words that mark a Start Menu shortcut as noise rather than an app.
const NOISE: [&str; 11] = [
    "uninstall",
    "uninst",
    "readme",
    "read me",
    "help",
    "documentation",
    "license",
    "website",
    "manual",
    "release notes",
    "changelog",
];

#[derive(Clone, Debug)]
pub enum Target {
    /// A `.lnk` / `.url` file in a Start Menu folder.
    Shortcut(PathBuf),
    /// An Application User Model ID, launched through `shell:AppsFolder`.
    Aumid(String),
}

#[derive(Clone, Debug)]
pub struct AppEntry {
    pub name: String,
    /// `name` lowercased once, for search and filtering.
    pub name_lower: String,
    /// Stable identity, used to attach the extracted icon.
    pub key: String,
    /// Top-level Start Menu folder the shortcut lives in, if any.
    pub folder: Option<String>,
    pub target: Target,
}

impl AppEntry {
    pub fn target_label(&self) -> String {
        match &self.target {
            Target::Shortcut(path) => path.display().to_string(),
            Target::Aumid(aumid) => format!("apps:{aumid}"),
        }
    }

    pub fn category(&self) -> Category {
        Category::of(&self.name)
    }

    /// Changes when the shortcut does; used to invalidate the icon cache.
    pub fn stamp(&self) -> u64 {
        match &self.target {
            Target::Shortcut(path) => std::fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|age| age.as_secs())
                .unwrap_or(0),
            Target::Aumid(_) => 0,
        }
    }

    /// Name the shell understands, for icon extraction.
    pub fn parsing_name(&self) -> String {
        match &self.target {
            Target::Shortcut(path) => path.to_string_lossy().to_string(),
            Target::Aumid(aumid) => format!("shell:AppsFolder\\{aumid}"),
        }
    }
}

/// Fast, synchronous index of Start Menu shortcuts. Store apps arrive later
/// via [`spawn_uwp_lookup`] so the window can appear immediately.
pub fn build_index() -> Vec<AppEntry> {
    let mut found = Vec::new();

    for root in shortcut_roots() {
        collect(&root, 0, &mut found, None);
    }

    finish(found)
}

/// Store apps, resolved synchronously (used by the icon diagnostic).
pub fn store_apps() -> Vec<AppEntry> {
    uwp_apps()
}

/// Store apps live in a virtual shell folder, so ask the shell for them in the
/// background and hand the result back over a channel.
pub fn spawn_uwp_lookup() -> Receiver<Vec<AppEntry>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(uwp_apps());
    });
    rx
}

/// A fingerprint of the Start Menu trees from their names and timestamps, so
/// the dock can tell apps were installed or removed without rescanning every
/// shortcut. Hashing names as well as times catches changes inside one clock
/// tick.
pub fn shortcut_roots_fingerprint() -> u64 {
    fingerprint(&shortcut_roots())
}

pub fn fingerprint(roots: &[PathBuf]) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for root in roots {
        stamp_tree(root, 0, &mut hasher);
    }
    hasher.finish()
}

fn stamp_tree(dir: &Path, depth: usize, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        path.hash(hasher);
        let Ok(meta) = path.metadata() else {
            continue;
        };
        if let Ok(modified) = meta.modified() {
            modified.hash(hasher);
        }
        if meta.is_dir() && depth < MAX_DEPTH {
            stamp_tree(&path, depth + 1, hasher);
        }
    }
}

pub fn merge(mut apps: Vec<AppEntry>, extra: Vec<AppEntry>) -> Vec<AppEntry> {
    apps.extend(extra);
    finish(apps)
}

fn finish(mut apps: Vec<AppEntry>) -> Vec<AppEntry> {
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    apps.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    apps
}

/// The Start menu folders the shortcuts are read from, for those that exist.
pub fn shortcut_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut push = |base: Option<String>, tail: &str| {
        if let Some(base) = base {
            // Normalize separators: shell APIs reject paths with '/' in them.
            let path: PathBuf = Path::new(&base).join(tail).components().collect();
            if path.is_dir() {
                roots.push(path);
            }
        }
    };
    push(
        std::env::var("ProgramData").ok(),
        "Microsoft/Windows/Start Menu/Programs",
    );
    push(
        std::env::var("AppData").ok(),
        "Microsoft/Windows/Start Menu/Programs",
    );
    push(
        std::env::var("LOCALAPPDATA").ok(),
        "Microsoft/Windows/Application Shortcuts",
    );
    roots
}

fn collect(dir: &Path, depth: usize, out: &mut Vec<AppEntry>, folder: Option<&str>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path: PathBuf = entry.path().components().collect();
        if path.is_dir() {
            // The first level below a Start Menu root is the folder name shown
            // in the Start menu.
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.to_string());
            match (folder, name) {
                (None, Some(name)) => collect(&path, depth + 1, out, Some(name.as_str())),
                _ => collect(&path, depth + 1, out, folder),
            }
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !matches!(
            ext.to_ascii_lowercase().as_str(),
            "lnk" | "url" | "appref-ms"
        ) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let name = stem.trim();
        if name.is_empty() || is_noise(name) {
            continue;
        }
        out.push(AppEntry {
            name: name.to_string(),
            name_lower: name.to_lowercase(),
            key: path.to_string_lossy().to_string(),
            folder: folder.map(|name| name.to_string()),
            target: Target::Shortcut(path),
        });
    }
}

fn is_noise(name: &str) -> bool {
    let lower = name.to_lowercase();
    NOISE.iter().any(|word| lower.contains(word))
}

fn uwp_apps() -> Vec<AppEntry> {
    let script = r#"$OutputEncoding = [System.Text.UTF8Encoding]::new(); [Console]::OutputEncoding = [System.Text.Encoding]::UTF8; Get-StartApps | ForEach-Object { if ($_.AppID -like '*!*') { "$($_.Name)|$($_.AppID)" } }"#;

    let output = Command::new(crate::sys::powershell())
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let Ok(output) = output else {
        return Vec::new();
    };

    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (name, aumid) = line.rsplit_once('|')?;
            let name = name.trim();
            let aumid = aumid.trim();
            if name.is_empty() || aumid.is_empty() {
                return None;
            }
            Some(AppEntry {
                name: name.to_string(),
                name_lower: name.to_lowercase(),
                key: format!("apps:{aumid}"),
                folder: None,
                target: Target::Aumid(aumid.to_string()),
            })
        })
        .collect()
}

/// Coarse grouping used by the category view, in display order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Category {
    Developer,
    Office,
    Internet,
    Media,
    Games,
    System,
    Utilities,
    Other,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Developer => "Developer",
            Category::Office => "Office",
            Category::Internet => "Internet",
            Category::Media => "Media",
            Category::Games => "Games",
            Category::System => "System",
            Category::Utilities => "Utilities",
            Category::Other => "Other",
        }
    }

    /// First keyword match wins, so earlier categories are the more specific.
    pub fn of(name: &str) -> Category {
        let name = name.to_lowercase();
        for (category, words) in CATEGORY_WORDS {
            if words.iter().any(|word| name.contains(word)) {
                return *category;
            }
        }
        Category::Other
    }
}

const CATEGORY_WORDS: &[(Category, &[&str])] = &[
    (
        Category::Developer,
        &[
            "visual studio",
            "code",
            "cursor",
            "android studio",
            "docker",
            "python",
            "anaconda",
            "conda",
            "powershell",
            "command prompt",
            "terminal",
            "sql",
            "database",
            "debug",
            "blend",
            "kicad",
            "arduino",
            "postman",
            "devenv",
            "cmake",
            "unity",
            "unreal",
            "x64",
            "x86",
            "cross tools",
            "package manager",
            "verifier",
            "tuning advisor",
            "deployment wizard",
            "developer",
            "sdk",
            "compiler",
            "git",
            "github",
            "node",
            "ollama",
            "rustrover",
            "fiddler",
            "orca",
            "justassembly",
            "justdecompile",
            "development kit",
            "cert kit",
            "vmcreate",
            "pcb editor",
            "schematic editor",
            "gerber",
            "drawing sheet",
            "freecad",
            "gpuview",
            "wsl",
            "performance toolkit",
            "sample desktop apps",
            "tools for desktop apps",
            "tools for uwp apps",
            "sample uwp apps",
            "inno setup",
        ],
    ),
    (
        Category::Office,
        &[
            "word",
            "excel",
            "outlook",
            "powerpoint",
            "onenote",
            "teams",
            "notion",
            "acrobat",
            "pdf",
            "office",
            "calendar",
            "mail",
            "scrivener",
        ],
    ),
    (
        Category::Internet,
        &[
            "edge",
            "chrome",
            "firefox",
            "browser",
            "discord",
            "slack",
            "zoom",
            "telegram",
            "whatsapp",
            "thunderbird",
        ],
    ),
    (
        Category::Media,
        &[
            "vlc",
            "spotify",
            "photos",
            "media",
            "obs",
            "audacity",
            "premiere",
            "photoshop",
            "gimp",
            "paint",
            "camera",
            "record",
            "music",
            "video",
            "player",
            "craft",
            "guitar",
            "hx edit",
        ],
    ),
    (
        Category::Games,
        &[
            "steam",
            "epic games",
            "battle.net",
            "minecraft",
            "game",
            "launcher",
            "gog",
            "vortex",
            "fallout",
        ],
    ),
    (
        Category::System,
        &[
            "settings",
            "control panel",
            "disk",
            "device manager",
            "services",
            "registry",
            "administrative",
            "task manager",
            "cleanup",
            "dfrgui",
            "defrag",
            "event viewer",
            "performance",
            "update",
            "backup",
            "security",
            "hyper-v",
            "resource monitor",
            "task scheduler",
            "system configuration",
            "system information",
            "print management",
            "recovery",
            "remote desktop",
            "iscsi",
            "odbc",
            "magnify",
            "narrator",
            "voice access",
            "live captions",
            "livecaptions",
            "fax",
            "on-screen keyboard",
            "diagnostic",
            "computer management",
            "voiceaccess",
        ],
    ),
    (
        Category::Utilities,
        &[
            "calculator",
            "notepad",
            "character map",
            "snipping",
            "explorer",
            "clock",
            "weather",
            "store",
            "zip",
            "rar",
            "bestcrypt",
            "key manager",
            "shell",
            "onedrive",
            "synology",
            "image converter",
            "run",
        ],
    ),
];

/// Loose subsequence match with bonuses for word starts and consecutive runs.
/// `haystack` must already be lowercase; callers keep that form on the entry.
pub fn fuzzy_score(haystack: &str, needle: &str) -> Option<f32> {
    if needle.is_empty() {
        return Some(0.0);
    }
    let hay: Vec<char> = haystack.chars().collect();
    let mut score = 0.0f32;
    let mut streak = 0.0f32;
    let mut cursor = 0usize;

    for want in needle.to_lowercase().chars() {
        if want.is_whitespace() {
            continue;
        }
        let mut matched = false;
        while cursor < hay.len() {
            let current = hay[cursor];
            cursor += 1;
            if current == want {
                score += 1.0 + streak * 2.0;
                streak += 1.0;
                if cursor == 1 || hay[cursor - 2] == ' ' || hay[cursor - 2] == '-' {
                    score += 3.0;
                }
                matched = true;
                break;
            }
            streak = 0.0;
        }
        if !matched {
            return None;
        }
    }

    // Prefer tighter, shorter names among equal matches.
    Some(score - hay.len() as f32 * 0.02)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rostod-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Vendor")).unwrap();
        dir
    }

    #[test]
    fn the_fingerprint_notices_added_and_removed_shortcuts() {
        let dir = scratch("fingerprint");
        std::fs::write(dir.join("Vendor").join("One.lnk"), b"x").unwrap();
        let before = fingerprint(std::slice::from_ref(&dir));

        std::fs::write(dir.join("Vendor").join("Two.lnk"), b"x").unwrap();
        let added = fingerprint(std::slice::from_ref(&dir));
        assert_ne!(before, added);

        std::fs::remove_file(dir.join("Vendor").join("One.lnk")).unwrap();
        let removed = fingerprint(std::slice::from_ref(&dir));
        assert_ne!(added, removed);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_untranged_tree_keeps_its_fingerprint() {
        let dir = scratch("stable");
        std::fs::write(dir.join("Vendor").join("One.lnk"), b"x").unwrap();
        let first = fingerprint(std::slice::from_ref(&dir));
        let second = fingerprint(std::slice::from_ref(&dir));
        assert_eq!(first, second);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn entry(name: &str) -> AppEntry {
        AppEntry {
            name: name.to_string(),
            name_lower: name.to_lowercase(),
            key: format!("k:{name}"),
            folder: None,
            target: Target::Aumid(name.to_string()),
        }
    }

    #[test]
    fn a_search_matches_letters_in_order_and_nothing_else() {
        assert_eq!(
            fuzzy_score("notepad", ""),
            Some(0.0),
            "no search matches all"
        );
        assert!(fuzzy_score("notepad", "ntpd").is_some());
        assert!(fuzzy_score("notepad", "dpn").is_none(), "out of order");
        assert!(fuzzy_score("notepad", "x").is_none());
        assert!(
            fuzzy_score("ab", "abc").is_none(),
            "more letters than the name has"
        );
        assert!(fuzzy_score("", "a").is_none());
        assert!(
            fuzzy_score("visual studio", "VS").is_some(),
            "the search is case-blind"
        );
        assert_eq!(
            fuzzy_score("a b", "a b"),
            fuzzy_score("a b", "ab"),
            "spaces in the search are skipped"
        );
    }

    #[test]
    fn a_better_match_scores_higher() {
        let score = |hay: &str, needle: &str| fuzzy_score(hay, needle).unwrap();
        assert!(
            score("notepad", "note") > score("a n o t e", "note"),
            "a run beats scattered letters"
        );
        assert!(
            score("visual studio", "vs") > score("avasts", "vs"),
            "word starts beat the middle"
        );
        assert!(
            score("note", "note") > score("note pad plus plus", "note"),
            "shorter wins a tie"
        );
    }

    #[test]
    fn a_name_is_filed_under_the_first_category_that_matches() {
        assert_eq!(Category::of("Visual Studio Code"), Category::Developer);
        assert_eq!(
            Category::of("POWERSHELL 7"),
            Category::Developer,
            "case is ignored"
        );
        assert_eq!(Category::of("Zyxwv Quux"), Category::Other);
        assert_eq!(Category::of(""), Category::Other);
        assert_eq!(Category::of("Zyxwv").label(), "Other");
        assert_eq!(entry("Visual Studio").category(), Category::Developer);
    }

    #[test]
    fn noise_is_told_from_apps() {
        for noise in [
            "Uninstall Foo",
            "Foo README",
            "foo HELP",
            "Release Notes",
            "Foo Changelog",
        ] {
            assert!(is_noise(noise), "{noise}");
        }
        for app in ["Notepad", "Visual Studio Code", "Calculator"] {
            assert!(!is_noise(app), "{app}");
        }
    }

    #[test]
    fn a_list_is_sorted_without_regard_to_case_and_keeps_one_of_each_name() {
        let list = merge(
            vec![entry("zeta"), entry("Alpha")],
            vec![entry("ALPHA"), entry("beta"), entry("alpha")],
        );
        let names: Vec<&str> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names.len(), 3, "{names:?}");
        assert_eq!(names[1..], ["beta", "zeta"]);
        assert!(names[0].eq_ignore_ascii_case("alpha"));
        assert!(merge(Vec::new(), Vec::new()).is_empty());
    }

    #[test]
    fn an_app_names_itself_the_way_the_shell_and_the_icon_cache_need() {
        let store = AppEntry {
            target: Target::Aumid("Pkg!App".to_string()),
            ..entry("Store App")
        };
        assert_eq!(store.parsing_name(), r"shell:AppsFolder\Pkg!App");
        assert_eq!(store.target_label(), "apps:Pkg!App");
        assert_eq!(store.stamp(), 0, "a Store app has no file to date");

        let missing = AppEntry {
            target: Target::Shortcut(PathBuf::from(r"C:\no\such\Thing.lnk")),
            ..entry("Thing")
        };
        assert_eq!(missing.parsing_name(), r"C:\no\such\Thing.lnk");
        assert_eq!(missing.stamp(), 0, "a shortcut that is gone has no date");
    }

    #[test]
    fn a_start_menu_tree_is_read_into_apps_with_their_folders() {
        let dir = scratch("collect");
        std::fs::write(dir.join("Top.lnk"), b"x").unwrap();
        std::fs::write(dir.join("Vendor").join("Tool.LNK"), b"x").unwrap();
        std::fs::write(dir.join("Vendor").join("Uninstall Tool.lnk"), b"x").unwrap();
        std::fs::write(dir.join("Vendor").join("notes.txt"), b"x").unwrap();
        std::fs::write(dir.join("Vendor").join(".lnk"), b"x").unwrap();
        std::fs::create_dir_all(dir.join("Vendor").join("Deeper")).unwrap();
        std::fs::write(dir.join("Vendor").join("Deeper").join("Inner.url"), b"x").unwrap();

        let mut found = Vec::new();
        collect(&dir, 0, &mut found, None);
        found.sort_by(|a, b| a.name.cmp(&b.name));
        let seen: Vec<(&str, Option<&str>)> = found
            .iter()
            .map(|e| (e.name.as_str(), e.folder.as_deref()))
            .collect();
        assert_eq!(
            seen,
            [
                ("Inner", Some("Vendor")),
                ("Tool", Some("Vendor")),
                ("Top", None)
            ],
            "noise, other files and a nameless shortcut are left out; the folder is the first level"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tree_deeper_than_the_limit_is_not_followed() {
        let dir = scratch("deep");
        let mut at = dir.clone();
        for level in 0..(MAX_DEPTH + 3) {
            at = at.join(format!("d{level}"));
        }
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("Far.lnk"), b"x").unwrap();
        let mut found = Vec::new();
        collect(&dir, 0, &mut found, None);
        assert!(found.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_is_not_there_gives_no_apps() {
        let mut found = Vec::new();
        collect(Path::new(r"C:\no\such\rostod\folder"), 0, &mut found, None);
        assert!(found.is_empty());
        assert_eq!(
            fingerprint(&[PathBuf::from(r"C:\no\such\rostod\folder")]),
            fingerprint(&[])
        );
    }
}
