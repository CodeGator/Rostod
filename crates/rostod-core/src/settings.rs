//! Persisted preferences (`%APPDATA%\Rostod\settings`), with the parts that
//! only mean something on this PC — window placement and the backups a bad
//! write can be undone from — in `%LOCALAPPDATA%\Rostod`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The folder the shell says the user's roaming data belongs in. Set once at
/// startup; until it is, nothing is saved.
static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// The folder for the data that never leaves this PC: window placement and the
/// backups. Set once at startup, beside [`DATA_DIR`].
static LOCAL_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Point the settings files at the folders Windows says to use. Without this
/// nothing is saved, which is what keeps a test run off a real profile.
pub fn init(data_dir: PathBuf, local_dir: PathBuf) {
    let _ = DATA_DIR.set(data_dir);
    let _ = LOCAL_DIR.set(local_dir);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    Category,
    NameGrid,
    NameList,
}

impl ViewMode {
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Category => "Category",
            ViewMode::NameGrid => "Grid",
            ViewMode::NameList => "List",
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            ViewMode::Category => "category",
            ViewMode::NameGrid => "name-grid",
            ViewMode::NameList => "name-list",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "category" => Some(ViewMode::Category),
            "name-grid" => Some(ViewMode::NameGrid),
            "name-list" => Some(ViewMode::NameList),
            _ => None,
        }
    }
}

/// Where the panel's colours come from.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark];

    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "Follow Windows",
            ThemeMode::Light => "Light",
            ThemeMode::Dark => "Dark",
        }
    }

    /// `None` leaves the choice to Windows.
    pub fn dark(self) -> Option<bool> {
        match self {
            ThemeMode::System => None,
            ThemeMode::Light => Some(false),
            ThemeMode::Dark => Some(true),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "system" => Some(ThemeMode::System),
            "light" => Some(ThemeMode::Light),
            "dark" => Some(ThemeMode::Dark),
            _ => None,
        }
    }
}

/// The shortcut that summons Rostod, in settings form.
pub const DEFAULT_HOTKEY: &str = "ctrl+alt+space";

/// The panel's size in logical points before it has ever been resized: the
/// redesigned Windows 11 Start menu's size, which Rostod stands in for.
pub const DEFAULT_WIDTH: f32 = 858.0;
pub const DEFAULT_HEIGHT: f32 = 890.0;

/// Where the panel sits on its monitor.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Anchor {
    /// Centred, a sixth of the way down, as Rostod has always opened.
    #[default]
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

impl Anchor {
    pub const ALL: [Anchor; 5] = [
        Anchor::Center,
        Anchor::Left,
        Anchor::Right,
        Anchor::Top,
        Anchor::Bottom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Anchor::Center => "Floating",
            Anchor::Left => "Left edge",
            Anchor::Right => "Right edge",
            Anchor::Top => "Top edge",
            Anchor::Bottom => "Bottom edge",
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Anchor::Center => "center",
            Anchor::Left => "left",
            Anchor::Right => "right",
            Anchor::Top => "top",
            Anchor::Bottom => "bottom",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "center" => Some(Anchor::Center),
            "left" => Some(Anchor::Left),
            "right" => Some(Anchor::Right),
            "top" => Some(Anchor::Top),
            "bottom" => Some(Anchor::Bottom),
            _ => None,
        }
    }
}

/// Whether the docked panel leaves a small handle on its edge, and whether the
/// handle is always on screen or only while the pointer is near it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Handle {
    Off,
    /// Nothing sits on the desktop until the pointer comes to the panel's edge.
    #[default]
    Hover,
    Always,
}

impl Handle {
    pub const ALL: [Handle; 3] = [Handle::Off, Handle::Hover, Handle::Always];

    pub fn label(self) -> &'static str {
        match self {
            Handle::Off => "Off",
            Handle::Hover => "On hover",
            Handle::Always => "Always",
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Handle::Off => "off",
            Handle::Hover => "hover",
            Handle::Always => "always",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "off" => Some(Handle::Off),
            "hover" => Some(Handle::Hover),
            "always" => Some(Handle::Always),
            _ => None,
        }
    }
}

/// Which display the panel opens on.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum MonitorChoice {
    #[default]
    Primary,
    /// The display under the mouse pointer when the panel is summoned.
    Cursor,
    /// A specific display, by its `\\.\DISPLAY1` device name.
    Device(String),
}

impl MonitorChoice {
    fn as_str(&self) -> String {
        match self {
            MonitorChoice::Primary => "primary".to_string(),
            MonitorChoice::Cursor => "cursor".to_string(),
            MonitorChoice::Device(device) => format!("device:{device}"),
        }
    }

    fn parse(text: &str) -> Self {
        let text = text.trim();
        if text == "cursor" {
            return MonitorChoice::Cursor;
        }
        if let Some(device) = text.strip_prefix("device:") {
            return MonitorChoice::Device(device.to_string());
        }
        MonitorChoice::Primary
    }
}

/// One entry of the Pinned grid: a single app, or a folder of apps.
#[derive(Clone, Debug, PartialEq)]
pub enum Pin {
    App(String),
    Folder { name: String, apps: Vec<String> },
}

/// An app the user took out of Rostod. The name is kept so the list can still
/// name it after its shortcut is gone.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HiddenApp {
    pub key: String,
    pub name: String,
}

/// How large a tab draws its tiles. Medium is the size tabs have always had,
/// so a profile written before sizes existed reads back unchanged.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TabSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl TabSize {
    pub fn label(self) -> &'static str {
        match self {
            TabSize::Small => "Small",
            TabSize::Medium => "Medium",
            TabSize::Large => "Large",
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            TabSize::Small => "small",
            TabSize::Medium => "medium",
            TabSize::Large => "large",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "small" => Some(TabSize::Small),
            "medium" => Some(TabSize::Medium),
            "large" => Some(TabSize::Large),
            _ => None,
        }
    }
}

/// A named page of apps, shown beside Start in its own tab.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Tab {
    pub name: String,
    /// App keys, in the order the page shows them.
    pub apps: Vec<String>,
    /// How large this page's tiles are drawn.
    pub size: TabSize,
}

#[derive(Clone, Debug)]
pub struct Settings {
    /// The view Start was last showing, so it reopens the same way.
    pub view: ViewMode,
    /// The Pinned section remembers "Show more" like the Start menu does.
    pub pins_expanded: bool,
    /// Which edge of its monitor the panel hugs.
    pub anchor: Anchor,
    /// Which display it opens on.
    pub monitor: MonitorChoice,
    /// Whether a handle on the docked edge can open the panel.
    pub handle: Handle,
    /// The panel's size in logical points, as it was last dragged out.
    pub width: f32,
    pub height: f32,
    /// Light or dark, or whatever Windows is using.
    pub theme: ThemeMode,
    /// Accent as `RRGGBB`; `None` follows the Windows accent.
    pub accent: Option<String>,
    /// Global summon shortcut, e.g. `ctrl+alt+space`.
    pub hotkey: String,
    /// Pinned entries in grid order. Empty until the user pins something;
    /// nothing is seeded, since a pin names a shortcut on this machine only.
    pub pins: Vec<Pin>,
    /// Whether this profile has ever had pins, so an empty list means the user
    /// emptied it rather than never had one. Set by an import, and by loading a
    /// profile that already holds pins.
    pub pins_imported: bool,
    /// Extra tabs after Start, in strip order.
    pub tabs: Vec<Tab>,
    /// Apps taken out of the panel, so a rescan does not bring them back.
    pub hidden: Vec<HiddenApp>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // Start's All apps opens as a grid of tiles.
            view: ViewMode::NameGrid,
            pins_expanded: false,
            anchor: Anchor::Center,
            monitor: MonitorChoice::Primary,
            handle: Handle::Hover,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            theme: ThemeMode::System,
            accent: None,
            hotkey: DEFAULT_HOTKEY.to_string(),
            pins: Vec::new(),
            pins_imported: false,
            tabs: Vec::new(),
            hidden: Vec::new(),
        }
    }
}

impl Settings {
    /// Add an app to a tab, if it is not in it already.
    pub fn tab_add_app(&mut self, tab: usize, key: &str) -> bool {
        let Some(tab) = self.tabs.get_mut(tab) else {
            return false;
        };
        if tab.apps.iter().any(|member| member == key) {
            return false;
        }
        tab.apps.push(key.to_string());
        true
    }

    /// Take an app out of Rostod: out of the list, the pins and every tab, so
    /// removing one cannot leave a stale tile behind.
    pub fn hide_app(&mut self, key: &str, name: &str) -> bool {
        if self.is_hidden(key) {
            return false;
        }
        self.hidden.push(HiddenApp {
            key: key.to_string(),
            name: name.to_string(),
        });
        self.unpin(key);
        for tab in &mut self.tabs {
            tab.apps.retain(|member| member != key);
        }
        true
    }

    /// Whether the user took this app out of the panel.
    pub fn is_hidden(&self, key: &str) -> bool {
        self.hidden.iter().any(|app| app.key == key)
    }

    /// Put a hidden app back into the list. Returns whether it was hidden.
    pub fn show_app(&mut self, key: &str) -> bool {
        let before = self.hidden.len();
        self.hidden.retain(|app| app.key != key);
        self.hidden.len() != before
    }

    /// Take an app out of a tab.
    pub fn tab_remove_app(&mut self, tab: usize, key: &str) {
        if let Some(tab) = self.tabs.get_mut(tab) {
            tab.apps.retain(|member| member != key);
        }
    }

    /// Whether the app is pinned, either on its own or inside a folder.
    pub fn is_pinned(&self, key: &str) -> bool {
        self.pins.iter().any(|pin| match pin {
            Pin::App(pinned) => pinned == key,
            Pin::Folder { apps, .. } => apps.iter().any(|member| member == key),
        })
    }

    /// Every pinned app key, including folder members.
    #[cfg(test)]
    pub fn pinned_keys(&self) -> Vec<String> {
        let mut keys = Vec::new();
        for pin in &self.pins {
            match pin {
                Pin::App(key) => keys.push(key.clone()),
                Pin::Folder { apps, .. } => keys.extend(apps.iter().cloned()),
            }
        }
        keys
    }

    /// Pin an app; Start puts a new pin at the end of the grid.
    pub fn pin_app(&mut self, key: &str) -> bool {
        if self.is_pinned(key) {
            return false;
        }
        self.pins.push(Pin::App(key.to_string()));
        self.pins_imported = true;
        true
    }

    /// Unpin an app wherever it is, dissolving a folder left with one pin.
    pub fn unpin(&mut self, key: &str) {
        for pin in &mut self.pins {
            if let Pin::Folder { apps, .. } = pin {
                apps.retain(|member| member != key);
            }
        }
        self.pins
            .retain(|pin| !matches!(pin, Pin::App(pinned) if pinned == key));
        self.dissolve_singletons();
    }

    /// "Move to front": promote the app out of any folder to the first slot.
    pub fn move_to_front(&mut self, key: &str) {
        let mut was_pinned = false;
        for pin in &mut self.pins {
            if let Pin::Folder { apps, .. } = pin {
                if apps.iter().any(|member| member == key) {
                    was_pinned = true;
                }
                apps.retain(|member| member != key);
            }
        }
        if self
            .pins
            .iter()
            .any(|pin| matches!(pin, Pin::App(pinned) if pinned == key))
        {
            was_pinned = true;
        }
        self.pins
            .retain(|pin| !matches!(pin, Pin::App(pinned) if pinned == key));
        self.dissolve_singletons();
        if was_pinned {
            self.pins.insert(0, Pin::App(key.to_string()));
        }
    }

    /// Move one pin in front of another while dragging, keeping the dragged
    /// entry's identity.
    pub fn reorder(&mut self, dragged: &str, target: &str) {
        let (Some(from), Some(to)) = (self.entry_index(dragged), self.entry_index(target)) else {
            return;
        };
        if from == to {
            return;
        }
        let moved = self.pins.remove(from);
        self.pins.insert(to.min(self.pins.len()), moved);
    }

    /// Drag one pin onto another: they become a folder where the leftmost of
    /// the two sat.
    pub fn group(&mut self, dragged: &str, target: &str) -> bool {
        let (Some(a), Some(b)) = (self.entry_index(dragged), self.entry_index(target)) else {
            return false;
        };
        let (early, late) = if a < b {
            (dragged, target)
        } else {
            (target, dragged)
        };
        self.pins
            .retain(|pin| !matches!(pin, Pin::App(key) if key == early || key == late));
        let at = a.min(b).min(self.pins.len());
        self.pins.insert(
            at,
            Pin::Folder {
                name: "Folder".to_string(),
                apps: vec![early.to_string(), late.to_string()],
            },
        );
        true
    }

    /// Drag a pin onto an existing folder tile.
    pub fn add_to_folder(&mut self, folder: &str, key: &str) -> bool {
        self.pins
            .retain(|pin| !matches!(pin, Pin::App(pinned) if pinned == key));
        let Some(Pin::Folder { apps, .. }) = self
            .pins
            .iter_mut()
            .find(|pin| matches!(pin, Pin::Folder { name, .. } if name == folder))
        else {
            return false;
        };
        if !apps.iter().any(|member| member == key) {
            apps.push(key.to_string());
        }
        true
    }

    /// Apps inside a pinned folder, in order.
    #[cfg(test)]
    pub fn folder_apps(&self, name: &str) -> Option<&[String]> {
        self.pins.iter().find_map(|pin| match pin {
            Pin::Folder { name: folder, apps } if folder == name => Some(apps.as_slice()),
            _ => None,
        })
    }

    /// Start removes a pin folder once only one pin is left; that pin stays.
    fn dissolve_singletons(&mut self) {
        let mut rebuilt = Vec::with_capacity(self.pins.len());
        for pin in std::mem::take(&mut self.pins) {
            match pin {
                Pin::Folder { apps, name } => match apps.len() {
                    0 => {}
                    1 => rebuilt.push(Pin::App(apps.into_iter().next().unwrap_or_default())),
                    _ => rebuilt.push(Pin::Folder { name, apps }),
                },
                app => rebuilt.push(app),
            }
        }
        self.pins = rebuilt;
    }

    /// Index of the top-level entry for this app (folders are not entries).
    fn entry_index(&self, key: &str) -> Option<usize> {
        self.pins
            .iter()
            .position(|pin| matches!(pin, Pin::App(pinned) if pinned == key))
    }
}

/// The preferences' file name, inside the roamed folder [`init`] names.
const PROFILE: &str = "settings";
/// The machine-only file: where the panel sits, and on which display.
const PLACEMENT: &str = "placement";

fn settings_file() -> Option<PathBuf> {
    if let Some(dir) = DATA_DIR.get() {
        return Some(dir.join(PROFILE));
    }
    let base = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(base).join("Rostod").join(PROFILE))
}

fn placement_file() -> Option<PathBuf> {
    if let Some(dir) = LOCAL_DIR.get() {
        return Some(dir.join(PLACEMENT));
    }
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("Rostod").join(PLACEMENT))
}

/// Where this copy keeps its preferences, once the shell has said where user
/// data lives. Preferences shows it, so the file can be found without guessing.
pub fn path() -> Option<PathBuf> {
    settings_file()
}

/// Where this copy keeps what never leaves this PC: window placement and the
/// backups of the preferences file.
pub fn local_folder() -> Option<PathBuf> {
    if let Some(dir) = LOCAL_DIR.get() {
        return Some(dir.clone());
    }
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("Rostod"))
}

/// What reading the profile found. A file that is there but cannot be read is
/// reported as such rather than as a fresh profile: nothing this run saves may
/// replace settings it never managed to see.
#[derive(Debug)]
pub enum Loaded {
    /// No profile yet: a new installation, or one the user cleared.
    Missing,
    Read(Settings),
    /// The file is there, but Windows would not hand it over.
    Unreadable(String),
}

pub fn load() -> Loaded {
    match (settings_file(), placement_file()) {
        (Some(prefs), Some(placement)) => load_from(&prefs, &placement),
        _ => Loaded::Missing,
    }
}

fn load_from(prefs: &Path, placement: &Path) -> Loaded {
    let mut text = match std::fs::read_to_string(prefs) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
        Err(err) => return Loaded::Unreadable(err.to_string()),
    };
    // Placement stays on the machine that made it. A profile written before it
    // had a file of its own still carries the lines, and they apply until the
    // next save moves them. The local file is read second, so it wins.
    if let Ok(placement) = std::fs::read_to_string(placement) {
        text.push_str(&placement);
    }
    note(&format!("load {}", prefs.display()), &text);
    Loaded::Read(parse(&text))
}

/// A debug-build trail of settings reads and writes, in `settings.log` beside
/// the file, so a value that comes back after being deleted can be traced to
/// the write that restored it.
#[cfg(debug_assertions)]
fn note(event: &str, text: &str) {
    use std::io::Write;

    let Some(path) = settings_file().map(|path| path.with_file_name("settings.log")) else {
        return;
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |age| age.as_secs());
    let exe = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let mut entry = format!("{stamp} pid={} exe={exe} {event}\n", std::process::id());
    for line in text.lines() {
        entry.push_str("    ");
        entry.push_str(line);
        entry.push('\n');
    }
    if let Ok(mut log) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = log.write_all(entry.as_bytes());
    }
}

#[cfg(not(debug_assertions))]
fn note(_event: &str, _text: &str) {}

pub fn save(settings: &Settings) {
    // Writing is reserved for a process that was told where the user's data
    // lives. A test binary never calls [`init`], so a run of the test suite
    // cannot overwrite a real profile with the fixtures it builds.
    let (Some(prefs), Some(local)) = (DATA_DIR.get(), LOCAL_DIR.get()) else {
        return;
    };
    save_to(prefs, local, settings);
}

fn save_to(prefs_dir: &Path, local_dir: &Path, settings: &Settings) {
    let path = prefs_dir.join(PROFILE);
    let text = render_preferences(settings);

    // A profile this process could not read is never replaced. The new lines
    // go beside it in `settings.new` instead, so a file Windows refused a
    // moment earlier cannot be lost to the save that follows.
    if path.exists() && std::fs::read(&path).is_err() {
        let _ = std::fs::write(prefs_dir.join("settings.new"), &text);
        return;
    }
    if std::fs::create_dir_all(prefs_dir).is_err() || std::fs::create_dir_all(local_dir).is_err() {
        return;
    }
    keep_backup(local_dir, &path);
    if !write_atomic(&path, &text) {
        return;
    }
    write_atomic(&local_dir.join(PLACEMENT), &render_placement(settings));
    note(&format!("save {}", path.display()), &text);
}

/// Write beside the file and rename, so a failed or partial write cannot leave
/// the user with no pins and no tabs.
fn write_atomic(path: &Path, text: &str) -> bool {
    let temp = path.with_extension("tmp");
    if std::fs::write(&temp, text).is_err() {
        return false;
    }
    std::fs::rename(&temp, path).is_ok()
}

/// Keep the preferences that are about to be replaced: `settings.bak` is the
/// copy from before the last write, and `settings.<version>.bak` the one from
/// before this version first wrote. Both live on this PC rather than roaming,
/// and nothing ever deletes them, so a release that reads an older profile
/// differently cannot cost the user their tabs and pins.
fn keep_backup(local_dir: &Path, path: &Path) {
    if !path.is_file() {
        return;
    }
    let _ = std::fs::copy(path, local_dir.join("settings.bak"));
    let before = local_dir.join(format!("settings.{}.bak", env!("CARGO_PKG_VERSION")));
    if !before.exists() {
        let _ = std::fs::copy(path, &before);
    }
}

/// Tab names travel inside one settings line, so control characters become
/// spaces.
pub fn clean_tab_name(name: &str) -> String {
    name.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_string()
}

fn parse(text: &str) -> Settings {
    let mut settings = Settings::default();
    // Sizes name their tab, so they apply once every tab has been read.
    let mut tab_sizes: Vec<(String, TabSize)> = Vec::new();

    for line in text.lines() {
        let line = line.trim_end();
        if let Some(value) = line.strip_prefix("view=") {
            if let Some(mode) = ViewMode::parse(value) {
                settings.view = mode;
            }
        } else if let Some(value) = line.strip_prefix("pins_expanded=") {
            settings.pins_expanded = value == "1" || value.eq_ignore_ascii_case("true");
        } else if let Some(value) = line.strip_prefix("anchor=") {
            if let Some(anchor) = Anchor::parse(value) {
                settings.anchor = anchor;
            }
        } else if let Some(value) = line.strip_prefix("monitor=") {
            settings.monitor = MonitorChoice::parse(value);
        } else if let Some(value) = line.strip_prefix("handle=") {
            if let Some(mode) = Handle::parse(value) {
                settings.handle = mode;
            }
        } else if let Some(value) = line.strip_prefix("size=") {
            // Out-of-range and unreadable sizes keep the default; the panel
            // clamps whatever it reads to its limits when it is placed.
            if let Some((width, height)) = value.split_once('x') {
                if let (Ok(width), Ok(height)) =
                    (width.trim().parse::<f32>(), height.trim().parse::<f32>())
                {
                    if width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0 {
                        settings.width = width;
                        settings.height = height;
                    }
                }
            }
        } else if let Some(value) = line.strip_prefix("theme=") {
            if let Some(mode) = ThemeMode::parse(value) {
                settings.theme = mode;
            }
        } else if let Some(value) = line.strip_prefix("accent=") {
            let value = value.trim();
            settings.accent = if value.is_empty() || value.eq_ignore_ascii_case("system") {
                None
            } else {
                Some(value.to_string())
            };
        } else if let Some(value) = line.strip_prefix("hotkey=") {
            let value = value.trim();
            if !value.is_empty() {
                settings.hotkey = value.to_string();
            }
        } else if let Some(value) = line.strip_prefix("pins_imported=") {
            settings.pins_imported = value == "1" || value.eq_ignore_ascii_case("true");
        } else if let Some(value) = line.strip_prefix("pin=") {
            if !value.is_empty() {
                settings.pins.push(Pin::App(value.to_string()));
            }
        } else if let Some(value) = line.strip_prefix("tab=") {
            let mut parts = value.split('\t');
            let name = parts.next().unwrap_or("Tab").trim().to_string();
            if !name.is_empty() {
                settings.tabs.push(Tab {
                    name,
                    apps: parts
                        .filter(|key| !key.is_empty())
                        .map(|key| key.to_string())
                        .collect(),
                    size: TabSize::default(),
                });
            }
        } else if let Some(value) = line.strip_prefix("tabsize=") {
            if let Some((name, size)) = value.split_once('\t') {
                if let Some(size) = TabSize::parse(size) {
                    tab_sizes.push((name.trim().to_string(), size));
                }
            }
        } else if let Some(value) = line.strip_prefix("hidden=") {
            let (key, name) = value.split_once('\t').unwrap_or((value, value));
            if !key.is_empty() {
                settings.hidden.push(HiddenApp {
                    key: key.to_string(),
                    name: name.to_string(),
                });
            }
        } else if let Some(value) = line.strip_prefix("folder=") {
            let mut parts = value.split('\t');
            let name = parts.next().unwrap_or("Folder");
            let apps: Vec<String> = parts
                .filter(|key| !key.is_empty())
                .map(|key| key.to_string())
                .collect();
            if apps.len() >= 2 {
                settings.pins.push(Pin::Folder {
                    name: name.to_string(),
                    apps,
                });
            }
        }
    }

    // A tab written before sizes existed has no line and keeps Medium.
    for (name, size) in tab_sizes {
        if let Some(tab) = settings.tabs.iter_mut().find(|tab| tab.name == name) {
            tab.size = size;
        }
    }

    // A list that already holds pins has been imported or never needed to be.
    if !settings.pins.is_empty() {
        settings.pins_imported = true;
    }
    settings
}

/// The whole profile in one text, so the round-trip tests cover both files at
/// once; a save writes the two halves to their own folders.
#[cfg(test)]
fn render(settings: &Settings) -> String {
    let mut out = render_preferences(settings);
    out.push_str(&render_placement(settings));
    out
}

/// The settings that follow the user between machines.
fn render_preferences(settings: &Settings) -> String {
    let mut out = String::new();
    out.push_str(&format!("view={}\n", settings.view.as_str()));
    out.push_str(&format!(
        "pins_expanded={}\n",
        if settings.pins_expanded { 1 } else { 0 }
    ));
    out.push_str(&format!("theme={}\n", settings.theme.as_str()));
    out.push_str(&format!(
        "accent={}\n",
        settings.accent.as_deref().unwrap_or("system")
    ));
    out.push_str(&format!("hotkey={}\n", settings.hotkey));
    out.push_str(&format!("handle={}\n", settings.handle.as_str()));
    out.push_str(&format!(
        "pins_imported={}\n",
        if settings.pins_imported { 1 } else { 0 }
    ));
    for tab in &settings.tabs {
        out.push_str(&format!(
            "tab={}\t{}\n",
            clean_tab_name(&tab.name),
            tab.apps.join("\t")
        ));
        // A separate line, so a build that predates sizes still reads the
        // tab's apps instead of taking a size token for an app key.
        out.push_str(&format!(
            "tabsize={}\t{}\n",
            clean_tab_name(&tab.name),
            tab.size.as_str()
        ));
    }
    for gone in &settings.hidden {
        out.push_str(&format!(
            "hidden={}\t{}\n",
            gone.key,
            clean_tab_name(&gone.name)
        ));
    }
    for pin in &settings.pins {
        match pin {
            Pin::App(key) => out.push_str(&format!("pin={key}\n")),
            Pin::Folder { name, apps } => {
                out.push_str(&format!("folder={name}\t{}\n", apps.join("\t")));
            }
        }
    }
    out
}

/// The settings that only mean something on this PC: where the panel sits and
/// which display it opens on. They are kept in the local data folder, so a
/// roamed profile cannot drag one machine's arrangement onto another.
fn render_placement(settings: &Settings) -> String {
    format!(
        "anchor={}\nmonitor={}\nsize={:.0}x{:.0}\n",
        settings.anchor.as_str(),
        settings.monitor.as_str(),
        settings.width,
        settings.height
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_round_trip_through_the_settings_file() {
        let mut settings = Settings::default();
        settings.tabs.push(Tab {
            name: "Dev".to_string(),
            apps: vec!["code".to_string(), "git".to_string()],
            size: TabSize::Large,
        });
        settings.tabs.push(Tab {
            name: "Empty".to_string(),
            apps: Vec::new(),
            size: TabSize::Medium,
        });
        let restored = parse(&render(&settings));
        assert_eq!(restored.tabs, settings.tabs);
    }

    #[test]
    fn a_tab_size_applies_to_the_tab_that_names_it() {
        let mut settings = Settings::default();
        for (name, size) in [("Dev", TabSize::Small), ("Games", TabSize::Medium)] {
            settings.tabs.push(Tab {
                name: name.to_string(),
                apps: Vec::new(),
                size,
            });
        }

        let restored = parse(&render(&settings));

        assert_eq!(restored.tabs[0].size, TabSize::Small);
        assert_eq!(restored.tabs[1].size, TabSize::Medium);
    }

    #[test]
    fn a_tab_without_a_size_line_stays_medium() {
        let restored = parse("tab=Dev\tcode\n");

        assert_eq!(restored.tabs[0].size, TabSize::Medium);
        assert_eq!(restored.tabs[0].apps, vec!["code".to_string()]);
    }

    #[test]
    fn an_unreadable_size_keeps_the_default() {
        let restored = parse("tab=Dev\tcode\ntabsize=Dev\thuge\n");

        assert_eq!(restored.tabs[0].size, TabSize::Medium);
    }

    #[test]
    fn control_characters_in_a_tab_name_cannot_write_other_lines() {
        let mut settings = Settings::default();
        settings.tabs.push(Tab {
            name: "Bad\tName\npin=evil".to_string(),
            apps: Vec::new(),
            size: TabSize::Medium,
        });
        let restored = parse(&render(&settings));
        assert_eq!(restored.tabs.len(), 1);
        assert_eq!(restored.tabs[0].name, "Bad Name pin=evil");
        assert!(restored.pins.is_empty());
    }

    #[test]
    fn a_profile_with_no_pins_stays_empty() {
        let mut settings = parse("view=category\n");

        assert!(settings.pins.is_empty());
        assert!(!settings.pins_imported);
        // Unpinning the last pin is not undone by a later start either.
        settings.pin_app("a");
        settings.unpin("a");
        let restored = parse(&render(&settings));
        assert!(restored.pins.is_empty());
        assert!(restored.pins_imported);
    }

    #[test]
    fn a_profile_that_already_has_pins_counts_as_imported() {
        let settings = parse("pin=C:\\Start Menu\\A.lnk\n");

        assert!(settings.pins_imported);
        assert!(parse(&render(&settings)).pins_imported);
    }

    #[test]
    fn removing_an_app_hides_it_and_takes_it_out_of_pins_and_tabs() {
        let mut settings = settings_with(&["code", "git"]);
        settings.tabs.push(Tab {
            name: "Dev".to_string(),
            apps: vec!["code".to_string(), "git".to_string()],
            size: TabSize::Medium,
        });

        assert!(settings.hide_app("code", "Code"));
        assert!(settings.is_hidden("code"));
        assert!(!settings.is_pinned("code"));
        assert_eq!(settings.tabs[0].apps, vec!["git".to_string()]);

        // Hiding the same app twice changes nothing, and the list survives a
        // save and load, so a rescan cannot bring the app back.
        assert!(!settings.hide_app("code", "Code"));
        assert_eq!(parse(&render(&settings)).hidden, settings.hidden);
    }

    #[test]
    fn a_hidden_app_can_be_put_back() {
        let mut settings = Settings::default();
        settings.hide_app(r"C:\Start Menu\Gone.lnk", "Gone");

        assert!(settings.show_app(r"C:\Start Menu\Gone.lnk"));
        assert!(settings.hidden.is_empty());
        assert!(parse(&render(&settings)).hidden.is_empty());
    }

    #[test]
    fn a_hidden_name_cannot_write_other_lines() {
        let mut settings = Settings::default();
        settings.hidden.push(HiddenApp {
            key: "k".to_string(),
            name: "Bad\npin=evil".to_string(),
        });

        let restored = parse(&render(&settings));

        assert_eq!(restored.hidden.len(), 1);
        assert!(restored.pins.is_empty());
    }

    #[test]
    fn an_app_can_sit_in_several_tabs() {
        let mut settings = Settings::default();
        for name in ["Dev", "Games"] {
            settings.tabs.push(Tab {
                name: name.to_string(),
                apps: Vec::new(),
                size: TabSize::Medium,
            });
        }
        assert!(settings.tab_add_app(0, "code"));
        assert!(settings.tab_add_app(1, "code"));
        assert!(!settings.tab_add_app(0, "code"));
        settings.tab_remove_app(0, "code");
        assert!(settings.tabs[0].apps.is_empty());
        assert_eq!(settings.tabs[1].apps, vec!["code".to_string()]);
    }

    fn settings_with(keys: &[&str]) -> Settings {
        let mut settings = Settings::default();
        for key in keys {
            settings.pin_app(key);
        }
        settings
    }

    #[test]
    fn dragging_one_pin_onto_another_makes_a_folder_in_grid_order() {
        let mut settings = settings_with(&["a", "b", "c"]);

        // Drag "c" onto "b": the folder takes the leftmost slot, and its
        // contents keep grid order.
        assert!(settings.group("c", "b"));

        assert_eq!(
            settings.pins,
            vec![
                Pin::App("a".to_string()),
                Pin::Folder {
                    name: "Folder".to_string(),
                    apps: vec!["b".to_string(), "c".to_string()],
                },
            ]
        );
    }

    #[test]
    fn a_folder_disappears_when_one_pin_is_left() {
        let mut settings = settings_with(&["a", "b", "c"]);
        settings.group("c", "b");

        settings.unpin("c");

        assert_eq!(
            settings.pins,
            vec![Pin::App("a".to_string()), Pin::App("b".to_string()),]
        );
    }

    #[test]
    fn a_pin_can_be_dragged_into_an_existing_folder() {
        let mut settings = settings_with(&["a", "b", "c", "d"]);
        settings.group("c", "b");

        assert!(settings.add_to_folder("Folder", "d"));

        assert_eq!(
            settings.folder_apps("Folder"),
            Some(["b".to_string(), "c".to_string(), "d".to_string()].as_slice())
        );
        // It moved out of the grid and into the folder.
        assert_eq!(settings.pinned_keys().len(), 4);
        assert!(!settings
            .pins
            .iter()
            .any(|pin| matches!(pin, Pin::App(key) if key == "d")));
    }

    #[test]
    fn move_to_front_pulls_a_pin_out_of_its_folder() {
        let mut settings = settings_with(&["a", "b", "c"]);
        settings.group("c", "b");

        settings.move_to_front("c");

        assert_eq!(settings.pins.first(), Some(&Pin::App("c".to_string())));
        assert_eq!(
            settings.pins,
            vec![
                Pin::App("c".to_string()),
                Pin::App("a".to_string()),
                Pin::App("b".to_string()),
            ]
        );
    }

    #[test]
    fn unpinning_a_folder_member_keeps_the_rest() {
        let mut settings = settings_with(&["a", "b", "c", "d"]);
        settings.group("b", "a");
        settings.add_to_folder("Folder", "c");

        settings.unpin("a");

        assert_eq!(
            settings.folder_apps("Folder"),
            Some(["b".to_string(), "c".to_string()].as_slice())
        );
        assert!(settings.is_pinned("b"));
        assert!(!settings.is_pinned("a"));
    }

    #[test]
    fn the_last_view_used_survives_a_restart() {
        let settings = Settings {
            view: ViewMode::NameList,
            ..Settings::default()
        };

        assert_eq!(parse(&render(&settings)).view, ViewMode::NameList);
    }

    #[test]
    fn appearance_settings_survive_a_save_and_load() {
        let settings = Settings {
            theme: ThemeMode::Dark,
            accent: Some("E3008C".to_string()),
            hotkey: "ctrl+shift+space".to_string(),
            ..Settings::default()
        };

        let restored = parse(&render(&settings));

        assert_eq!(restored.theme, ThemeMode::Dark);
        assert_eq!(restored.accent.as_deref(), Some("E3008C"));
        assert_eq!(restored.hotkey, "ctrl+shift+space");
    }

    #[test]
    fn following_windows_is_the_default_accent_and_shortcut() {
        let restored = parse("theme=bogus\naccent=system\n");

        assert_eq!(restored.theme, ThemeMode::System);
        assert_eq!(restored.accent, None);
        assert_eq!(restored.hotkey, DEFAULT_HOTKEY);
    }

    #[test]
    fn placement_survives_a_save_and_load() {
        let settings = Settings {
            anchor: Anchor::Right,
            monitor: MonitorChoice::Device(r"\\.\DISPLAY2".to_string()),
            ..Settings::default()
        };

        let restored = parse(&render(&settings));

        assert_eq!(restored.anchor, Anchor::Right);
        assert_eq!(
            restored.monitor,
            MonitorChoice::Device(r"\\.\DISPLAY2".to_string())
        );
    }

    #[test]
    fn saving_writes_where_init_points_the_files() {
        // The one test that names folders of its own; every other test leaves
        // the files unwritten, which is what keeps a test run off a profile.
        let prefs = std::env::temp_dir().join(format!("rostod-settings-{}", std::process::id()));
        let local = prefs.join("local");
        init(prefs.clone(), local.clone());
        let settings = Settings {
            width: 900.0,
            height: 650.0,
            ..Settings::default()
        };

        save(&settings);

        let text = std::fs::read_to_string(prefs.join("settings")).expect("a written profile");
        let placed = std::fs::read_to_string(local.join("placement")).expect("a placed panel");
        // Placement is not part of the roamed profile.
        assert!(!text.contains("size=") && !text.contains("anchor="));
        let restored = parse(&format!("{text}{placed}"));
        assert_eq!((restored.width, restored.height), (900.0, 650.0));
        let _ = std::fs::remove_dir_all(&prefs);
    }

    #[test]
    fn a_save_keeps_the_profile_it_replaces() {
        let prefs = scratch("backup");
        let local = scratch("backup-local");
        let path = prefs.join("settings");
        std::fs::write(&path, "tab=Keep\tcode\n").unwrap();
        let settings = Settings {
            view: ViewMode::NameList,
            ..Settings::default()
        };

        save_to(&prefs, &local, &settings);

        let saved = std::fs::read_to_string(&path).unwrap();
        assert_eq!(parse(&saved).view, ViewMode::NameList);
        assert_eq!(
            std::fs::read_to_string(local.join("settings.bak")).unwrap(),
            "tab=Keep\tcode\n"
        );
        // Placement went to the machine-only file, not the roamed profile.
        assert!(!saved.contains("anchor=") && !saved.contains("size="));
        assert!(local.join("placement").is_file());
        let _ = std::fs::remove_dir_all(&prefs);
        let _ = std::fs::remove_dir_all(&local);
    }

    #[test]
    fn the_first_save_of_a_version_keeps_the_profile_from_before_it() {
        let prefs = scratch("version-backup");
        let local = scratch("version-backup-local");
        let path = prefs.join("settings");
        let before = local.join(format!("settings.{}.bak", env!("CARGO_PKG_VERSION")));
        std::fs::write(&path, "tab=Older\tcode\n").unwrap();

        save_to(&prefs, &local, &Settings::default());
        assert_eq!(
            std::fs::read_to_string(&before).unwrap(),
            "tab=Older\tcode\n"
        );

        // Later saves of this version leave that copy alone, so the profile
        // from the release before this one stays recoverable.
        std::fs::write(&path, "tab=Newer\tcode\n").unwrap();
        save_to(&prefs, &local, &Settings::default());
        assert_eq!(
            std::fs::read_to_string(&before).unwrap(),
            "tab=Older\tcode\n"
        );
        let _ = std::fs::remove_dir_all(&prefs);
        let _ = std::fs::remove_dir_all(&local);
    }

    #[test]
    fn a_profile_it_cannot_read_is_left_alone() {
        let prefs = scratch("unreadable");
        let local = scratch("unreadable-local");
        // A folder where the file should be: present, but unreadable as a file.
        let path = prefs.join("settings");
        std::fs::create_dir_all(&path).unwrap();
        let settings = Settings {
            view: ViewMode::NameList,
            ..Settings::default()
        };

        save_to(&prefs, &local, &settings);

        assert!(path.is_dir());
        assert_eq!(
            parse(&std::fs::read_to_string(prefs.join("settings.new")).unwrap()).view,
            ViewMode::NameList
        );
        let _ = std::fs::remove_dir_all(&prefs);
        let _ = std::fs::remove_dir_all(&local);
    }

    #[test]
    fn a_missing_profile_is_told_apart_from_one_that_cannot_be_read() {
        let dir = scratch("load");
        let placement = dir.join("placement");
        assert!(matches!(
            load_from(&dir.join("settings"), &placement),
            Loaded::Missing
        ));

        std::fs::create_dir_all(dir.join("settings")).unwrap();
        assert!(matches!(
            load_from(&dir.join("settings"), &placement),
            Loaded::Unreadable(_)
        ));

        std::fs::write(dir.join("profile"), "tab=Dev\tcode\n").unwrap();
        assert!(matches!(
            load_from(&dir.join("profile"), &placement),
            Loaded::Read(_)
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn placement_moves_out_of_the_roamed_profile_on_the_next_save() {
        let prefs = scratch("roamed");
        let local = scratch("roamed-local");
        // A profile written before placement had a file of its own still holds
        // the lines; they apply, then the save moves them.
        std::fs::write(
            prefs.join("settings"),
            "anchor=right\nmonitor=cursor\nsize=900x700\n",
        )
        .unwrap();

        let Loaded::Read(settings) = load_from(&prefs.join("settings"), &local.join("placement"))
        else {
            panic!("a readable profile");
        };
        assert_eq!(settings.anchor, Anchor::Right);
        assert_eq!(settings.monitor, MonitorChoice::Cursor);

        save_to(&prefs, &local, &settings);

        let roamed = std::fs::read_to_string(prefs.join("settings")).unwrap();
        assert!(!roamed.contains("anchor=") && !roamed.contains("size="));
        let placed = std::fs::read_to_string(local.join("placement")).unwrap();
        assert!(placed.contains("anchor=right"));
        assert!(placed.contains("size=900x700"));
        let _ = std::fs::remove_dir_all(&prefs);
        let _ = std::fs::remove_dir_all(&local);
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rostod-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_resized_panel_reopens_at_that_size() {
        let settings = Settings {
            width: 880.0,
            height: 720.0,
            ..Settings::default()
        };

        let restored = parse(&render(&settings));

        assert_eq!((restored.width, restored.height), (880.0, 720.0));
        // A file without the line, or with a size it cannot read, keeps the
        // default the panel has always opened at.
        let untouched = parse("view=category\nsize=wide\n");
        assert_eq!(
            (untouched.width, untouched.height),
            (DEFAULT_WIDTH, DEFAULT_HEIGHT)
        );
    }

    #[test]
    fn settings_without_placement_fall_back_to_the_defaults() {
        let restored = parse("view=name-grid\npins_expanded=1\npin=a\n");

        assert_eq!(restored.anchor, Anchor::Center);
        assert_eq!(restored.monitor, MonitorChoice::Primary);
        assert_eq!(restored.pins.len(), 1);
        // A profile written before the handle existed keeps it out of the way
        // until the pointer comes to the edge.
        assert_eq!(restored.handle, Handle::Hover);
    }

    #[test]
    fn the_handle_setting_survives_a_save_and_load() {
        let always = Settings {
            handle: Handle::Always,
            ..Settings::default()
        };
        assert_eq!(parse(&render(&always)).handle, Handle::Always);

        let off = Settings {
            handle: Handle::Off,
            ..Settings::default()
        };
        assert_eq!(parse(&render(&off)).handle, Handle::Off);
    }

    #[test]
    fn folders_survive_a_save_and_load() {
        let mut settings = settings_with(&["a", "b", "c"]);
        settings.group("c", "b");
        settings.pins_expanded = true;
        settings.view = ViewMode::NameList;

        let restored = parse(&render(&settings));

        assert_eq!(restored.pins, settings.pins);
        assert_eq!(restored.view, ViewMode::NameList);
        assert!(restored.pins_expanded);
    }
}
