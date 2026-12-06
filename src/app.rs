//! The launcher window: search, pinned apps, app views, keyboard navigation,
//! footer.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, FontFamily, FontId, Id, Layout, Margin, Rect, RichText, Rounding,
    Sense, Stroke, Vec2,
};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};

use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::apps::{self, AppEntry, Category, Target};
use crate::context;
use crate::icons;
use crate::monitors;
use crate::settings::{self, Anchor, MonitorChoice, Pin, Settings, ThemeMode, ViewMode};
use crate::single;
use crate::startup;
use crate::sync;
use crate::theme::Theme;
use crate::tray;

pub const WIN_W: f32 = 760.0;
pub const WIN_H: f32 = 600.0;

const GAP: f32 = 8.0;
const INDENT: f32 = 18.0;
const GRID_COLS: usize = 3;
const GRID_H: f32 = 50.0;
const LIST_H: f32 = 39.0;
/// Pinned tiles, like the Start menu's grid.
const PIN_COLS: usize = 8;
const PIN_H: f32 = 104.0;
const PIN_GAP: f32 = 4.0;
/// Category cards per row, each a 2x2 preview with the name below.
const CARD_COLS: usize = 4;
const CARD_H: f32 = 150.0;

/// Accent swatches offered on the Themes page.
const ACCENTS: [(&str, u8, u8, u8); 8] = [
    ("0078D4", 0x00, 0x78, 0xD4),
    ("00B7C3", 0x00, 0xB7, 0xC3),
    ("107C10", 0x10, 0x7C, 0x10),
    ("FFB900", 0xFF, 0xB9, 0x00),
    ("E3008C", 0xE3, 0x00, 0x8C),
    ("8764B8", 0x87, 0x64, 0xB8),
    ("E81123", 0xE8, 0x11, 0x23),
    ("767676", 0x76, 0x76, 0x76),
];

/// Pages of the Preferences window, one pane each.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum PrefPage {
    #[default]
    General,
    Themes,
    Keys,
    Startup,
}

impl PrefPage {
    const ALL: [PrefPage; 4] = [
        PrefPage::General,
        PrefPage::Themes,
        PrefPage::Keys,
        PrefPage::Startup,
    ];

    fn label(self) -> &'static str {
        match self {
            PrefPage::General => "General",
            PrefPage::Themes => "Themes",
            PrefPage::Keys => "Key bindings",
            PrefPage::Startup => "Startup",
        }
    }
}
/// Breathing room between the fixed Pinned block and the scrolling list.
const PIN_GUTTER: f32 = 18.0;
const PIN_ROWS: usize = 2;
/// The Start menu only keeps a category when it holds at least this many apps;
/// the rest fall into "Other".
const MIN_GROUP: usize = 3;
const DEFAULT_PINS: usize = 8;

type IconMessage = (String, egui::TextureHandle);

/// One line of the current view.
enum Item {
    App(usize),
    Folder {
        name: String,
        count: usize,
        expanded: bool,
    },
    /// A pinned folder in the fixed Pinned grid; its apps open in a flyout.
    PinFolder { name: String, apps: Vec<usize> },
    /// A category card in the Category view: a 2x2 preview and a name.
    Category { name: String, apps: Vec<usize> },
}

/// A resolved pinned entry: an app, or a folder of apps, in grid order.
enum PinCell {
    App(usize),
    Folder { name: String, apps: Vec<usize> },
}

/// What a pin dragged across the pinned grid is currently over.
enum DropTarget {
    Pin(String),
    Folder(String),
}

/// A heading above a group of rows.
enum Header {
    /// Single initial letter, used by the alphabetical list view.
    Letter(String),
    /// The pinned grid's heading, which carries the Show more/less toggle.
    Pinned { expanded: bool },
}

impl Header {
    #[cfg(test)]
    fn text(&self) -> &str {
        match self {
            Header::Letter(text) => text,
            Header::Pinned { .. } => "Pinned",
        }
    }
}

/// One visual line. Pinned rows and app rows have different geometry, so each
/// row carries its own column count and height.
struct Row {
    header: Option<Header>,
    items: Vec<Item>,
    cols: usize,
    height: f32,
    /// Contents of an expanded Start Menu folder are inset.
    indented: bool,
}

/// Layout of the visible apps for the current view. Both drawing and keyboard
/// navigation read this, so arrows always match what is on screen.
struct Plan {
    rows: Vec<Row>,
    pinned_total: usize,
    /// Leading rows that form the fixed Pinned block (header plus grid rows).
    pinned_rows: usize,
}

impl Plan {
    fn build(
        results: &[usize],
        apps: &[AppEntry],
        mode: ViewMode,
        pinned: &[PinCell],
        pins_expanded: bool,
        expanded_folders: &HashSet<String>,
        query_active: bool,
    ) -> Self {
        let mut rows = Vec::new();
        let mut pinned_rows = 0usize;

        // The pinned grid sits above All and is hidden while searching, as in
        // the Start menu.
        if !query_active && !pinned.is_empty() {
            rows.push(Row {
                header: Some(Header::Pinned {
                    expanded: pins_expanded,
                }),
                items: Vec::new(),
                cols: PIN_COLS,
                height: PIN_H,
                indented: false,
            });
            let visible = if pins_expanded {
                pinned.len()
            } else {
                (PIN_COLS * PIN_ROWS).min(pinned.len())
            };
            for chunk in pinned[..visible].chunks(PIN_COLS) {
                rows.push(grid_row(
                    chunk
                        .iter()
                        .map(|cell| match cell {
                            PinCell::App(index) => Item::App(*index),
                            PinCell::Folder { name, apps } => Item::PinFolder {
                                name: name.clone(),
                                apps: apps.clone(),
                            },
                        })
                        .collect(),
                    PIN_COLS,
                    PIN_H,
                ));
            }
            // Everything from here down scrolls under the fixed pinned block.
            pinned_rows = rows.len();
        }

        // Search results always read as one plain grid, whatever view is
        // selected; only "All" has category/letter structure.
        if query_active {
            for chunk in results.chunks(GRID_COLS) {
                rows.push(grid_row(
                    chunk.iter().map(|&index| Item::App(index)).collect(),
                    GRID_COLS,
                    GRID_H,
                ));
            }
            return Self {
                rows,
                pinned_total: 0,
                pinned_rows: 0,
            };
        }

        match mode {
            ViewMode::NameList => {
                // Like the Start menu's All apps list: alphabetical with a
                // header for each initial letter, Start Menu folders kept as
                // expandable groups.
                let mut folders: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
                for &index in results {
                    if let Some(folder) = apps[index].folder.as_deref() {
                        folders.entry(folder).or_default().push(index);
                    }
                }
                // A folder holding a single app is pointless.
                folders.retain(|_, members| members.len() >= 2);

                let mut folded: HashSet<usize> = HashSet::new();
                let mut entries: Vec<(String, Item)> = Vec::with_capacity(results.len());
                for (name, members) in &folders {
                    folded.extend(members.iter().copied());
                    entries.push((
                        name.to_string(),
                        Item::Folder {
                            name: name.to_string(),
                            count: members.len(),
                            expanded: expanded_folders.contains(*name),
                        },
                    ));
                }
                for &index in results {
                    if !folded.contains(&index) {
                        entries.push((apps[index].name.clone(), Item::App(index)));
                    }
                }
                entries.sort_by_cached_key(|(name, _)| name.to_lowercase());

                let mut current: Option<char> = None;
                for (name, item) in entries {
                    let letter = initial(&name);
                    if current != Some(letter) {
                        current = Some(letter);
                        rows.push(Row {
                            header: Some(Header::Letter(letter.to_string())),
                            items: Vec::new(),
                            cols: 1,
                            height: LIST_H,
                            indented: false,
                        });
                    }
                    let children = match &item {
                        Item::Folder {
                            name,
                            expanded: true,
                            ..
                        } => folders.get(name.as_str()).cloned().unwrap_or_default(),
                        _ => Vec::new(),
                    };
                    rows.push(list_row(item));
                    // Folder contents stay under their folder instead of being
                    // sorted into the main list, like the Start menu.
                    for child in children {
                        rows.push(indented_row(Item::App(child)));
                    }
                }
            }
            ViewMode::NameGrid => {
                for chunk in results.chunks(GRID_COLS) {
                    rows.push(grid_row(
                        chunk.iter().map(|&index| Item::App(index)).collect(),
                        GRID_COLS,
                        GRID_H,
                    ));
                }
            }
            ViewMode::Category => {
                let mut buckets: BTreeMap<Category, Vec<usize>> = BTreeMap::new();
                for &index in results {
                    buckets.entry(apps[index].category()).or_default().push(index);
                }

                let mut groups: Vec<(Category, Vec<usize>)> = Vec::new();
                let mut other: Vec<usize> = Vec::new();
                for (category, members) in buckets {
                    if category == Category::Other || members.len() < MIN_GROUP {
                        other.extend(members);
                    } else {
                        groups.push((category, members));
                    }
                }
                if !other.is_empty() {
                    groups.push((Category::Other, other));
                }

                for chunk in groups.chunks(CARD_COLS) {
                    rows.push(grid_row(
                        chunk
                            .iter()
                            .map(|(category, members)| Item::Category {
                                name: category.label().to_string(),
                                apps: members.iter().take(4).copied().collect(),
                            })
                            .collect(),
                        CARD_COLS,
                        CARD_H,
                    ));
                }
            }
        }

        Self {
            rows,
            pinned_total: pinned.len(),
            pinned_rows,
        }
    }

    fn len(&self) -> usize {
        self.rows.iter().map(|row| row.items.len()).sum()
    }

    fn item_at(&self, position: usize) -> Option<&Item> {
        let mut seen = 0;
        for row in &self.rows {
            if position < seen + row.items.len() {
                return row.items.get(position - seen);
            }
            seen += row.items.len();
        }
        None
    }

    /// Move a whole row up or down, keeping the column when that row is long
    /// enough.
    fn vertical(&self, position: usize, direction: isize) -> usize {
        let Some((row, column)) = self.locate(position) else {
            return position;
        };
        let mut candidate = row as isize + direction;
        while candidate >= 0 && (candidate as usize) < self.rows.len() {
            let index = candidate as usize;
            if !self.rows[index].items.is_empty() {
                return self.position_in(index, column);
            }
            candidate += direction;
        }
        position
    }

    fn locate(&self, position: usize) -> Option<(usize, usize)> {
        let mut seen = 0;
        for (index, row) in self.rows.iter().enumerate() {
            if row.items.is_empty() {
                continue;
            }
            if position < seen + row.items.len() {
                return Some((index, position - seen));
            }
            seen += row.items.len();
        }
        None
    }

    fn position_in(&self, row_index: usize, column: usize) -> usize {
        let mut seen = 0;
        for (index, row) in self.rows.iter().enumerate() {
            if row.items.is_empty() {
                continue;
            }
            if index == row_index {
                return seen + column.min(row.items.len() - 1);
            }
            seen += row.items.len();
        }
        0
    }
}

fn grid_row(items: Vec<Item>, cols: usize, height: f32) -> Row {
    Row {
        header: None,
        items,
        cols,
        height,
        indented: false,
    }
}

fn list_row(item: Item) -> Row {
    grid_row(vec![item], 1, LIST_H)
}

fn indented_row(item: Item) -> Row {
    Row {
        indented: true,
        ..list_row(item)
    }
}

fn initial(name: &str) -> char {
    name.chars()
        .next()
        .map(|first| {
            if first.is_alphabetic() {
                first.to_ascii_uppercase()
            } else {
                '#'
            }
        })
        .unwrap_or('#')
}

/// Pinned tiles sit closer together than list rows, as in Start.
fn pinned_tile_width(content_width: f32) -> f32 {
    let columns = PIN_COLS as f32;
    ((content_width - PIN_GAP * (columns - 1.0)) / columns - 1.0).max(60.0)
}

fn tile_width(content_width: f32, cols: usize) -> f32 {
    if cols <= 1 {
        (content_width - 2.0).max(120.0)
    } else {
        let columns = cols as f32;
        ((content_width - GAP * (columns - 1.0)) / columns - 1.0).max(60.0)
    }
}

/// A right-click menu choice that changes state or hands work to the shell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AppCommand {
    Pin(bool),
    MoveToFront,
    OpenLocation,
    RunAsAdmin,
    AppSettings,
    Uninstall,
}

/// The menu an app tile or row offers, in Start's order.
fn app_menu(
    ui: &mut egui::Ui,
    entry: &AppEntry,
    pinned: bool,
    in_pins: bool,
    can_remove: bool,
) -> Option<AppCommand> {
    let mut chosen = None;
    if in_pins && ui.button("Move to front").clicked() {
        chosen = Some(AppCommand::MoveToFront);
    }
    let label = if pinned {
        "Unpin from Start"
    } else {
        "Pin to Start"
    };
    if ui.button(label).clicked() {
        chosen = Some(AppCommand::Pin(!pinned));
    }
    if matches!(entry.target, Target::Shortcut(_)) {
        ui.separator();
        if ui.button("Run as administrator").clicked() {
            chosen = Some(AppCommand::RunAsAdmin);
        }
        if ui.button("Open file location").clicked() {
            chosen = Some(AppCommand::OpenLocation);
        }
    }
    ui.separator();
    if ui.button("App settings").clicked() {
        chosen = Some(AppCommand::AppSettings);
    }
    if can_remove && ui.button("Uninstall").clicked() {
        chosen = Some(AppCommand::Uninstall);
    }
    if chosen.is_some() {
        ui.close_menu();
    }
    chosen
}

/// Interactions collected while drawing, applied after the panel closes.
#[derive(Default)]
struct Actions {
    view: Option<ViewMode>,
    command: Option<(usize, AppCommand)>,
    toggle_pins: bool,
    open_letters: bool,
    launch: Option<usize>,
    folder: Option<String>,
    open_folder: Option<(String, Vec<String>, egui::Pos2)>,
}

pub struct RostodApp {
    apps: Vec<AppEntry>,
    query: String,
    selected: usize,
    scroll_to_selected: bool,
    focus_search: bool,
    search_focused: bool,
    /// Key of the app a click or Enter asked to open. Resolved by key when it
    /// runs, so a background rescan cannot put another app under that slot.
    pending_launch: Option<String>,
    show_requested: Arc<AtomicBool>,
    _hotkey_manager: Option<GlobalHotKeyManager>,
    hotkey_ok: bool,
    ever_focused: bool,
    positioned: bool,
    letter_panel: bool,
    scroll_to_letter: Option<char>,
    /// Pin currently being dragged to a new position.
    drag_pin: Option<String>,
    drop_target: Option<DropTarget>,
    open_folder: Option<(String, Vec<String>)>,
    view_menu_open: bool,
    view_menu_opened: Instant,
    view_menu_anchor: Option<egui::Pos2>,
    folder_anchor: Option<egui::Pos2>,
    /// The click that opens a popup must not also be read as "clicked away".
    folder_opened: Instant,
    preferences_open: bool,
    preferences_opened: Instant,
    pref_page: PrefPage,
    /// The registered global summon shortcut, if one took.
    hotkey: Option<HotKey>,
    /// Whether the Key bindings page is waiting for a key press.
    recording_hotkey: bool,
    /// Why the last press could not be used as a shortcut.
    hotkey_note: Option<String>,
    /// Whether the sign-in entry starts this copy of Rostod.
    start_at_login: bool,
    startup_note: Option<String>,
    /// Launched at sign-in: hide the panel once the event loop is running.
    start_hidden: bool,
    folders_expanded: HashSet<String>,
    settings: Settings,
    store_rx: Option<Receiver<Vec<AppEntry>>>,
    /// Store apps, kept so a shortcut rescan can be merged with them.
    uwp: Vec<AppEntry>,
    /// A shortcut rescan running in the background, if one is.
    rescan_rx: Option<Receiver<Vec<AppEntry>>>,
    /// Fingerprint of the Start Menu trees when they were last read.
    roots_fingerprint: u64,
    last_watch: Instant,
    /// Registry uninstallers, scanned once in the background at startup.
    uninstall_rx: Option<Receiver<context::Uninstallers>>,
    uninstallers: context::Uninstallers,
    icons: HashMap<String, egui::TextureHandle>,
    egui_ctx: egui::Context,
    icon_tx: Sender<IconMessage>,
    icon_rx: Receiver<IconMessage>,
    sync_tx: Sender<Option<Vec<sync::PinEntry>>>,
    sync_rx: Receiver<Option<Vec<sync::PinEntry>>>,
    /// A Start layout waiting for the packaged-app list so its UWP pins match.
    pending_sync: Option<Vec<sync::PinEntry>>,
    sync_status: Option<String>,
    theme: Theme,
    last_theme_check: Instant,
    /// Windows can refuse to hand focus to a summoned window; don't let the
    /// resulting focus-loss immediately hide it again.
    show_grace: Instant,
    /// Displays on this machine, refreshed whenever the panel is placed.
    monitors: Vec<monitors::Monitor>,
    /// Re-place once a move has settled: the DPI can change in flight.
    reposition_at: Option<Instant>,
    /// Tray icon, created on the first update once the event loop is pumping.
    _tray: Option<tray::Tray>,
    tray_tried: bool,
}

impl RostodApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        apps: Vec<AppEntry>,
        show_requested: Arc<AtomicBool>,
        start_hidden: bool,
    ) -> Self {
        Theme::install_fonts(&cc.egui_ctx);
        let theme = Theme::load();
        theme.apply(&cc.egui_ctx);

        // Settings first: the saved summon shortcut is registered below.
        //
        // First run: start with a few pins so the section is discoverable, the
        // way Windows ships default tiles.
        let settings = match settings::load() {
            Some(saved) => saved,
            None => {
                let mut fresh = Settings::default();
                for app in apps.iter().take(DEFAULT_PINS) {
                    fresh.pin_app(&app.key);
                }
                fresh
            }
        };

        let (manager, hotkey, hotkey_ok) = register_hotkey(&settings.hotkey);

        // Wake the UI from any thread when the global hotkey fires.
        {
            let ctx = cc.egui_ctx.clone();
            let flag = show_requested.clone();
            std::thread::spawn(move || {
                let receiver = GlobalHotKeyEvent::receiver();
                loop {
                    match receiver.recv_timeout(Duration::from_millis(500)) {
                        Ok(event) => {
                            if event.state() == HotKeyState::Pressed {
                                flag.store(true, Ordering::Relaxed);
                                // A hidden window is not repainted, so it has to
                                // be shown directly before frames resume.
                                single::raise_primary_window();
                                ctx.request_repaint();
                            }
                        }
                        Err(_) => continue,
                    }
                }
            });
        }

        let (icon_tx, icon_rx) = mpsc::channel();
        let (sync_tx, sync_rx) = mpsc::channel();
        icons::spawn_loader(cc.egui_ctx.clone(), apps.clone(), icon_tx.clone());
        single::watch_show_requests(show_requested.clone(), cc.egui_ctx.clone());

        Self {
            apps,
            query: String::new(),
            selected: 0,
            scroll_to_selected: false,
            focus_search: true,
            search_focused: true,
            pending_launch: None,
            show_requested,
            _hotkey_manager: manager,
            hotkey_ok,
            ever_focused: false,
            positioned: false,
            letter_panel: false,
            scroll_to_letter: None,
            drag_pin: None,
            drop_target: None,
            open_folder: None,
            view_menu_open: false,
            view_menu_opened: Instant::now(),
            view_menu_anchor: None,
            folder_anchor: None,
            folder_opened: Instant::now(),
            preferences_open: false,
            preferences_opened: Instant::now(),
            pref_page: PrefPage::General,
            hotkey,
            recording_hotkey: false,
            hotkey_note: None,
            start_at_login: startup::current(),
            startup_note: None,
            start_hidden,
            folders_expanded: HashSet::new(),
            settings,
            store_rx: Some(apps::spawn_uwp_lookup()),
            uwp: Vec::new(),
            rescan_rx: None,
            roots_fingerprint: apps::shortcut_roots_fingerprint(),
            last_watch: Instant::now(),
            uninstall_rx: Some(context::spawn_uninstall_scan()),
            uninstallers: context::Uninstallers::new(),
            icons: HashMap::new(),
            egui_ctx: cc.egui_ctx.clone(),
            icon_tx,
            icon_rx,
            sync_tx,
            sync_rx,
            pending_sync: None,
            sync_status: None,
            theme,
            last_theme_check: Instant::now(),
            show_grace: Instant::now(),
            monitors: monitors::list(),
            reposition_at: None,
            _tray: None,
            tray_tried: false,
        }
    }

    fn results(&self) -> Vec<usize> {
        let query = self.query.trim();
        if query.is_empty() {
            return (0..self.apps.len()).collect();
        }
        let mut scored: Vec<(f32, usize)> = self
            .apps
            .iter()
            .enumerate()
            .filter_map(|(index, app)| apps::fuzzy_score(&app.name, query).map(|s| (s, index)))
            .collect();
        scored.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.cmp(&b.1))
        });
        scored.into_iter().map(|(_, index)| index).collect()
    }

    /// Pinned entries resolved to app indices, in grid order.
    fn pinned_cells(&self) -> Vec<PinCell> {
        let mut cells = Vec::new();
        for pin in &self.settings.pins {
            match pin {
                Pin::App(key) => {
                    if let Some(index) = self.apps.iter().position(|app| &app.key == key) {
                        cells.push(PinCell::App(index));
                    }
                }
                Pin::Folder { name, apps } => {
                    let resolved: Vec<usize> = apps
                        .iter()
                        .filter_map(|key| self.apps.iter().position(|app| &app.key == key))
                        .collect();
                    if !resolved.is_empty() {
                        cells.push(PinCell::Folder {
                            name: name.clone(),
                            apps: resolved,
                        });
                    }
                }
            }
        }
        cells
    }

    fn set_view(&mut self, mode: ViewMode) {
        if self.settings.view == mode {
            return;
        }
        self.settings.view = mode;
        self.selected = 0;
        self.scroll_to_selected = true;
        settings::save(&self.settings);
    }

    /// Carry out a command chosen from an app's right-click menu.
    fn run_app_command(&mut self, index: usize, command: AppCommand) {
        match command {
            AppCommand::Pin(want) => {
                let key = self.apps[index].key.clone();
                let already = self.settings.is_pinned(&key);
                if want && !already {
                    self.pin_app(&key);
                } else if !want && already {
                    self.unpin_app(&key);
                }
            }
            AppCommand::MoveToFront => {
                let key = self.apps[index].key.clone();
                self.settings.move_to_front(&key);
                settings::save(&self.settings);
            }
            AppCommand::OpenLocation => {
                let _ = context::open_location(&self.apps[index]);
            }
            AppCommand::RunAsAdmin => {
                let _ = context::run_as_admin(&self.apps[index]);
            }
            AppCommand::AppSettings => {
                let _ = context::app_settings();
            }
            AppCommand::Uninstall => {
                let _ = context::uninstall(&self.apps[index], &self.uninstallers);
            }
        }
    }

    fn pin_app(&mut self, key: &str) {
        if self.settings.pin_app(key) {
            settings::save(&self.settings);
        }
    }

    fn unpin_app(&mut self, key: &str) {
        self.settings.unpin(key);
        settings::save(&self.settings);
    }

    /// A pin was dropped: fold it into a folder, add it to one, or keep the
    /// live-reordered result.
    fn finish_pin_drag(&mut self) {
        let dragged = self.drag_pin.take();
        let target = self.drop_target.take();
        let changed = match (dragged, target) {
            (Some(dragged), Some(DropTarget::Pin(key))) => self.settings.group(&dragged, &key),
            (Some(dragged), Some(DropTarget::Folder(name))) => {
                self.settings.add_to_folder(&name, &dragged)
            }
            (Some(_), None) => true,
            _ => false,
        };
        if changed {
            settings::save(&self.settings);
        }
    }

    fn toggle_folder(&mut self, name: String) {
        if !self.folders_expanded.remove(&name) {
            self.folders_expanded.insert(name);
        }
    }

    fn hide(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        self.query.clear();
        self.selected = 0;
        self.letter_panel = false;
        self.drag_pin = None;
        self.drop_target = None;
        self.open_folder = None;
        self.view_menu_open = false;
        self.preferences_open = false;
        self.ever_focused = false;
    }

    fn pump_hotkey(&mut self, ctx: &egui::Context) {
        if self.show_requested.swap(false, Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.query.clear();
            self.selected = 0;
            self.letter_panel = false;
            self.drag_pin = None;
            self.drop_target = None;
            self.open_folder = None;
            self.view_menu_open = false;
            self.preferences_open = false;
            self.focus_search = true;
            self.show_grace = Instant::now() + Duration::from_millis(600);
            // Look for newly installed apps straight away, not after a tick.
            self.last_watch = Instant::now() - Duration::from_secs(5);
            self.refresh_theme(ctx, true);
            self.place(ctx);
            self.reposition_at = Some(Instant::now() + Duration::from_millis(300));
        }
    }

    fn pump_store_apps(&mut self) {
        let received = match &self.store_rx {
            Some(rx) => match rx.try_recv() {
                Ok(list) => Some(list),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    self.store_rx = None;
                    None
                }
            },
            None => None,
        };
        if let Some(list) = received {
            self.store_rx = None;
            icons::spawn_loader(self.egui_ctx.clone(), list.clone(), self.icon_tx.clone());
            self.uwp = list.clone();
            self.apps = apps::merge(std::mem::take(&mut self.apps), list);
        }
    }

    /// Rebuild the list when the Start Menu changes under us, so an app
    /// installed while Rostod runs appears without a restart.
    fn refresh_apps_if_changed(&mut self) {
        if self.rescan_rx.is_some() || self.last_watch.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.last_watch = Instant::now();
        let fingerprint = apps::shortcut_roots_fingerprint();
        if fingerprint == self.roots_fingerprint {
            return;
        }
        self.roots_fingerprint = fingerprint;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(apps::build_index());
        });
        self.rescan_rx = Some(rx);
    }

    fn pump_rescan(&mut self) {
        let Some(rx) = self.rescan_rx.as_ref() else {
            return;
        };
        let received = match rx.try_recv() {
            Ok(list) => Some(list),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.rescan_rx = None;
                None
            }
        };
        let Some(shortcuts) = received else {
            return;
        };
        self.rescan_rx = None;
        let fresh = apps::merge(shortcuts, self.uwp.clone());
        // Only the icons that arrived with the new apps need loading.
        let missing: Vec<AppEntry> = fresh
            .iter()
            .filter(|app| !self.icons.contains_key(&app.key))
            .cloned()
            .collect();
        icons::spawn_loader(self.egui_ctx.clone(), missing, self.icon_tx.clone());
        self.apps = fresh;
        self.selected = self.selected.min(self.apps.len().saturating_sub(1));
    }

    fn pump_uninstallers(&mut self) {
        let received = match &self.uninstall_rx {
            Some(rx) => match rx.try_recv() {
                Ok(found) => Some(found),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    self.uninstall_rx = None;
                    None
                }
            },
            None => None,
        };
        if let Some(found) = received {
            self.uninstall_rx = None;
            self.uninstallers = found;
        }
    }

    fn pump_icons(&mut self) {
        while let Ok((key, texture)) = self.icon_rx.try_recv() {
            self.icons.insert(key, texture);
        }
    }

    /// Put the panel on the chosen monitor, hugging the chosen edge.
    fn place(&mut self, ctx: &egui::Context) {
        self.monitors = monitors::list();
        let Some(monitor) = monitors::resolve(&self.monitors, &self.settings.monitor) else {
            return;
        };
        let (x, y) = monitors::anchor_pos(
            &monitor.work,
            monitor.scale,
            (WIN_W, WIN_H),
            self.settings.anchor,
        );
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
        self.positioned = true;
    }

    fn handle_focus(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if focused {
            self.ever_focused = true;
        } else if self.ever_focused && Instant::now() >= self.show_grace {
            self.hide(ctx);
        }
    }

    /// Windows changes theme and accent live; poll the registry and restyle.
    fn refresh_theme(&mut self, ctx: &egui::Context, force: bool) {
        if !force && self.last_theme_check.elapsed() < Duration::from_millis(750) {
            return;
        }
        self.last_theme_check = Instant::now();
        let fresh = Theme::load().with_overrides(self.settings.theme.dark(), self.accent_override());
        if fresh != self.theme {
            self.theme = fresh;
            self.theme.apply(ctx);
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context, plan: &Plan) {
        // Recording only lives while the settings page is open.
        if self.recording_hotkey && !self.preferences_open {
            self.recording_hotkey = false;
            self.hotkey_note = None;
        }
        // A shortcut being recorded belongs to the settings page, not the panel.
        if self.recording_hotkey {
            return;
        }
        let count = plan.len();

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.view_menu_open {
                self.view_menu_open = false;
            } else if self.preferences_open {
                self.preferences_open = false;
            } else if self.open_folder.is_some() {
                self.open_folder = None;
            } else if self.letter_panel {
                self.letter_panel = false;
            } else {
                self.hide(ctx);
            }
        }

        let command = ctx.input(|i| i.modifiers.command);
        if command {
            if ctx.input(|i| i.key_pressed(egui::Key::Num1)) {
                self.set_view(ViewMode::Category);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Num2)) {
                self.set_view(ViewMode::NameGrid);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Num3)) {
                self.set_view(ViewMode::NameList);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::P)) {
                if let Some(Item::App(index)) = plan.item_at(self.selected) {
                    let key = self.apps[*index].key.clone();
                    if self.settings.is_pinned(&key) {
                        self.unpin_app(&key);
                    } else {
                        self.pin_app(&key);
                    }
                }
            }
        }

        // With the list focused, typing a letter jumps to that group. While the
        // search field has focus, letters are search input instead.
        if !self.search_focused && self.query.trim().is_empty() {
            let typed = ctx.input(|i| {
                i.events.iter().find_map(|event| match event {
                    egui::Event::Text(text) => text.chars().next(),
                    _ => None,
                })
            });
            if let Some(letter) = typed.filter(|letter| letter.is_alphabetic()) {
                self.scroll_to_letter = Some(letter.to_ascii_uppercase());
                self.scroll_to_selected = false;
            }
        }

        if count == 0 {
            return;
        }

        if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            self.selected = plan.vertical(self.selected, 1);
            self.scroll_to_selected = true;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
            self.selected = plan.vertical(self.selected, -1);
            self.scroll_to_selected = true;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
            self.selected = (self.selected + 1).min(count - 1);
            self.scroll_to_selected = true;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
            self.selected = self.selected.saturating_sub(1);
            self.scroll_to_selected = true;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            match plan.item_at(self.selected) {
                Some(Item::App(index)) => {
                    self.pending_launch = Some(self.apps[*index].key.clone())
                }
                Some(Item::Folder { name, .. }) => {
                    let name = name.clone();
                    self.toggle_folder(name);
                }
                Some(Item::PinFolder { name, apps }) => {
                    let keys = apps.iter().map(|&app| self.apps[app].key.clone()).collect();
                    self.open_folder = Some((name.clone(), keys));
                    self.folder_anchor = None;
                    self.folder_opened = Instant::now();
                }
                Some(Item::Category { name, apps }) => {
                    let keys = apps.iter().map(|&app| self.apps[app].key.clone()).collect();
                    self.open_folder = Some((name.clone(), keys));
                    self.folder_anchor = None;
                    self.folder_opened = Instant::now();
                }
                None => {}
            }
        }
    }

    fn draw(&mut self, ctx: &egui::Context, plan: &Plan) {
        let theme = self.theme;
        let footer_h = 34.0;
        let icons: Vec<Option<egui::TextureHandle>> = self
            .apps
            .iter()
            .map(|app| self.icons.get(&app.key).cloned())
            .collect();
        let pinned_set: HashSet<String> = self.settings.pinned_keys().into_iter().collect();
        let mut actions = Actions::default();

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme.panel)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(18.0, 16.0)),
            )
            .show(ctx, |ui| {
                ui.set_min_size(ui.available_size());

                // Windows' pill-shaped search field, complete with a
                // magnifier drawn at the left.
                let search = egui::Frame::none()
                    .fill(theme.surface)
                    .rounding(Rounding::same(20.0))
                    .inner_margin(Margin::symmetric(16.0, 9.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (icon_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            let center = icon_rect.center();
                            let stroke = Stroke::new(1.4_f32, theme.dim);
                            ui.painter().circle_stroke(
                                egui::pos2(center.x - 1.0, center.y - 1.0),
                                5.0,
                                stroke,
                            );
                            ui.painter().line_segment(
                                [
                                    egui::pos2(center.x + 3.0, center.y + 3.0),
                                    egui::pos2(center.x + 6.5, center.y + 6.5),
                                ],
                                stroke,
                            );
                            ui.add_space(6.0);
                            let response = ui.add_sized(
                                [ui.available_width(), 20.0],
                                egui::TextEdit::singleline(&mut self.query)
                                    .frame(false)
                                    .hint_text(RichText::new("Search apps").color(theme.dim))
                                    .font(FontId::proportional(13.5))
                                    .desired_width(f32::INFINITY),
                            );
                            if self.focus_search {
                                response.request_focus();
                                self.focus_search = false;
                            }
                            response
                        })
                        .inner
                    });
                self.search_focused = search.inner.has_focus();

                ui.add_space(12.0);
                let strong = FontFamily::Name("strong".into());

                // The Pinned block is fixed; only the All section below it
                // scrolls.
                let pinned_items: usize = plan.rows[..plan.pinned_rows]
                    .iter()
                    .map(|row| row.items.len())
                    .sum();
                self.draw_pinned_block(
                    ui,
                    &plan.rows[..plan.pinned_rows],
                    plan.pinned_total,
                    &pinned_set,
                    &mut actions,
                );
                if plan.pinned_rows > 0 {
                    ui.add_space(PIN_GUTTER);
                }

                // The All header and the view picker, like Start's "All" and
                // "View: Category" row.
                ui.horizontal(|ui| {
                    let heading = if self.query.trim().is_empty() {
                        "All".to_string()
                    } else {
                        format!("{} results", plan.len())
                    };
                    ui.label(
                        RichText::new(heading)
                            .font(FontId::new(15.0, strong.clone()))
                            .color(theme.text),
                    );
                    if self.query.trim().is_empty() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let label = format!("View: {} ▼", self.settings.view.label());
                            let button = egui::Button::new(
                                RichText::new(label).size(13.0).color(theme.text),
                            )
                            .frame(false);
                            let response = ui.add(button);
                            if response.clicked() {
                                self.view_menu_open = !self.view_menu_open;
                                self.view_menu_opened = Instant::now();
                                self.view_menu_anchor = Some(response.rect.right_bottom());
                            }
                        });
                    }
                });
                ui.add_space(8.0);

                let scroll_height = (ui.available_height() - footer_h).max(80.0);
                egui::ScrollArea::vertical()
                    .id_salt("rostod_all")
                    .max_height(scroll_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(GAP, GAP);

                        let content_width = ui.available_width();
                        let mut scrolled = false;
                        let mut position = pinned_items;

                        for row in &plan.rows[plan.pinned_rows..] {
                            match &row.header {
                                Some(Header::Pinned { expanded }) => {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("Pinned")
                                                .font(FontId::new(11.5, strong.clone()))
                                                .color(theme.dim),
                                        );
                                        if plan.pinned_total > PIN_COLS * PIN_ROWS {
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    let label = if *expanded {
                                                        "Show less"
                                                    } else {
                                                        "Show more"
                                                    };
                                                    let button = egui::Button::new(
                                                        RichText::new(label)
                                                            .size(11.0)
                                                            .color(theme.accent_fg()),
                                                    )
                                                    .frame(false);
                                                    if ui.add(button).clicked() {
                                                        actions.toggle_pins = true;
                                                    }
                                                },
                                            );
                                        }
                                    });
                                    ui.add_space(4.0);
                                    continue;
                                }
                                Some(Header::Letter(text)) => {
                                    if position > 0 {
                                        ui.add_space(6.0);
                                    }
                                    let button = egui::Button::new(
                                        RichText::new(text)
                                            .font(FontId::new(15.0, strong.clone()))
                                            .color(theme.dim),
                                    )
                                    .frame(false)
                                    .min_size(Vec2::new(0.0, 20.0));
                                    let response = ui.add(button);
                                    if response.clicked() {
                                        actions.open_letters = true;
                                    }
                                    let letter = text.chars().next();
                                    if letter.is_some() && self.scroll_to_letter == letter {
                                        ui.scroll_to_rect(response.rect, Some(Align::TOP));
                                        if position < plan.len() {
                                            self.selected = position;
                                        }
                                        self.scroll_to_selected = false;
                                        self.scroll_to_letter = None;
                                    }
                                    ui.add_space(2.0);
                                    continue;
                                }
                                None => {}
                            }
                            if row.items.is_empty() {
                                continue;
                            }

                            let mut width = tile_width(content_width, row.cols);
                            if row.indented {
                                width = (width - INDENT).max(80.0);
                            }
                            let height = row.height;
                            let indented = row.indented;

                            ui.horizontal(|ui| {
                                if indented {
                                    ui.add_space(INDENT);
                                }
                                for item in &row.items {
                                    let selected = position == self.selected;
                                    match item {
                                        Item::App(index) => {
                                            let index = *index;
                                            let app = &self.apps[index];
                                            let response = app_tile(
                                                ui,
                                                &theme,
                                                app,
                                                icons[index].as_ref(),
                                                width,
                                                height,
                                                selected,
                                            );

                                            if response.hovered() {
                                                self.selected = position;
                                                self.scroll_to_selected = false;
                                            }
                                            if response.clicked() {
                                                actions.launch = Some(index);
                                            }
                                            if selected && self.scroll_to_selected && !scrolled {
                                                response.scroll_to_me(Some(Align::Center));
                                                scrolled = true;
                                            }

                                            let is_pinned = pinned_set.contains(&app.key);
                                            let can_remove =
                                                context::uninstallable(app, &self.uninstallers);
                                            response.context_menu(|ui| {
                                                if let Some(command) =
                                                    app_menu(ui, app, is_pinned, false, can_remove)
                                                {
                                                    actions.command = Some((index, command));
                                                }
                                            });
                                        }
                                        Item::Folder {
                                            name,
                                            count,
                                            expanded,
                                        } => {
                                            let response = folder_tile(
                                                ui, &theme, name, *count, *expanded, width,
                                                selected,
                                            );
                                            if response.hovered() {
                                                self.selected = position;
                                                self.scroll_to_selected = false;
                                            }
                                            if response.clicked() {
                                                actions.folder = Some(name.clone());
                                            }
                                            if selected && self.scroll_to_selected && !scrolled {
                                                response.scroll_to_me(Some(Align::Center));
                                                scrolled = true;
                                            }
                                        }
                                        // Pinned folders live above this list only.
                                        Item::PinFolder { .. } => {}
                                        Item::Category { name, apps } => {
                                            let icons: Vec<Option<egui::TextureHandle>> = apps
                                                .iter()
                                                .map(|&app| {
                                                    self.icons.get(&self.apps[app].key).cloned()
                                                })
                                                .collect();
                                            let response = category_card(
                                                ui, &theme, name, &icons, width, selected,
                                            );
                                            if response.hovered() {
                                                self.selected = position;
                                                self.scroll_to_selected = false;
                                            }
                                            if response.clicked() {
                                                let keys: Vec<String> = apps
                                                    .iter()
                                                    .map(|&app| self.apps[app].key.clone())
                                                    .collect();
                                                actions.open_folder = Some((
                                                    name.clone(),
                                                    keys,
                                                                                        response.rect.left_bottom(),
                                ));
                                            }
                                            if selected && self.scroll_to_selected && !scrolled {
                                                response.scroll_to_me(Some(Align::Center));
                                                scrolled = true;
                                            }
                                        }
                                    }
                                    position += 1;
                                }
                            });
                        }

                        if scrolled {
                            self.scroll_to_selected = false;
                        }
                        if plan.len() == 0 {
                            ui.add_space(12.0);
                            ui.label(RichText::new("No apps match that search").color(theme.dim));
                        }
                    });

                ui.horizontal(|ui| {
                    let left = format!("Rostod  ·  {} apps", self.apps.len());
                    ui.label(RichText::new(left).size(11.0).color(theme.dim));
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new("arrows move  ·  enter opens  ·  right-click pins")
                            .size(11.0)
                            .color(theme.dim),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let gear = gear_button(ui, &theme, self.preferences_open, 16.0);
                        if gear.clicked() {
                            self.preferences_open = !self.preferences_open;
                            self.preferences_opened = Instant::now();
                            if self.preferences_open {
                                self.start_at_login = startup::current();
                            }
                        }
                        ui.add_space(10.0);
                        let hint = if self.hotkey_ok {
                            pretty_hotkey(&self.settings.hotkey).to_lowercase()
                        } else {
                            "hotkey unavailable".to_string()
                        };
                        ui.label(RichText::new(hint).size(11.0).color(theme.dim));
                    });
                });
            });

        if let Some(mode) = actions.view {
            self.set_view(mode);
        }
        if let Some((index, command)) = actions.command {
            self.run_app_command(index, command);
        }
        if actions.toggle_pins {
            self.settings.pins_expanded = !self.settings.pins_expanded;
            settings::save(&self.settings);
        }
        if let Some(folder) = actions.folder {
            self.toggle_folder(folder);
        }
        if actions.open_letters {
            self.letter_panel = true;
        }
        if let Some(index) = actions.launch {
            self.pending_launch = Some(self.apps[index].key.clone());
        }
        if let Some((title, keys, anchor)) = actions.open_folder {
            self.open_folder = Some((title, keys));
            self.folder_anchor = Some(anchor);
            self.folder_opened = Instant::now();
        }
        self.draw_view_menu(ctx);

        self.draw_letter_panel(ctx);
        self.draw_folder_overlay(ctx);
        self.draw_preferences(ctx);
    }

    /// The Pinned section, fixed above the scrolling All area.
    fn draw_pinned_block(
        &mut self,
        ui: &mut egui::Ui,
        rows: &[Row],
        pinned_total: usize,
        pinned_set: &HashSet<String>,
        actions: &mut Actions,
    ) {
        let Some((header, grid)) = rows.split_first() else {
            return;
        };

        let theme = self.theme;
        let strong = FontFamily::Name("strong".into());
        let expanded = matches!(header.header, Some(Header::Pinned { expanded: true }));

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Pinned")
                    .font(FontId::new(15.0, strong.clone()))
                    .color(theme.text),
            );
            if pinned_total > PIN_COLS * PIN_ROWS {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if expanded {
                        "Show less ▲"
                    } else {
                        "Show more ▼"
                    };
                    let button = egui::Button::new(
                        RichText::new(label).size(13.0).color(theme.text),
                    )
                    .frame(false);
                    if ui.add(button).clicked() {
                        actions.toggle_pins = true;
                    }
                });
            }
        });
        ui.add_space(4.0);

        // Expanded pins can outgrow the window; the block itself scrolls then,
        // while still keeping its place above All.
        let content_height: f32 = grid.iter().map(|row| row.height + PIN_GAP).sum();
        let limit = (ui.available_height() * 0.55).max(PIN_H);
        let height = content_height.min(limit);
        if height <= 0.0 {
            return;
        }

        let content_width = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt("rostod_pinned")
            .max_height(height)
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(PIN_GAP, PIN_GAP);
                let width = pinned_tile_width(content_width);
                let mut position = 0usize;
                let mut scrolled = false;
                let mut released = false;

                // While a pin is dragged, the drop target is re-decided every
                // frame from what the pointer is actually over.
                if self.drag_pin.is_some() {
                    self.drop_target = None;
                }

                for row in grid {
                    ui.horizontal(|ui| {
                        for item in &row.items {
                            let selected = position == self.selected;
                            match item {
                                Item::App(index) => {
                                    let index = *index;
                                    let app = &self.apps[index];
                                    let icon = self.icons.get(&app.key).cloned();
                                    let key = app.key.clone();
                                    let dragging = self.drag_pin.as_deref() == Some(key.as_str());
                                    let grouping = matches!(
                                        &self.drop_target,
                                        Some(DropTarget::Pin(target)) if target == &key
                                    );
                                    let response = pinned_tile(
                                        ui,
                                        &theme,
                                        app,
                                        icon.as_ref(),
                                        width,
                                        selected,
                                        dragging,
                                        grouping,
                                    );

                                    if response.hovered() {
                                        self.selected = position;
                                        self.scroll_to_selected = false;
                                    }
                                    if response.clicked() {
                                        actions.launch = Some(index);
                                    }
                                    if selected && self.scroll_to_selected && !scrolled {
                                        response.scroll_to_me(Some(Align::Center));
                                        scrolled = true;
                                    }

                                    if response.drag_started() {
                                        self.drag_pin = Some(key.clone());
                                        self.drop_target = None;
                                    }
                                    // Over the middle of another pin the drop
                                    // groups them; over its edges it reorders.
                                    if let Some(dragged) = self.drag_pin.clone() {
                                        if response.contains_pointer() && dragged != key {
                                            if let Some(pointer) = ui.ctx().pointer_latest_pos() {
                                                if middle(response.rect).contains(pointer) {
                                                    self.drop_target =
                                                        Some(DropTarget::Pin(key.clone()));
                                                } else {
                                                    self.drop_target = None;
                                                    self.settings.reorder(&dragged, &key);
                                                }
                                            }
                                        }
                                    }
                                    if response.drag_stopped() {
                                        released = true;
                                    }

                                    let is_pinned = pinned_set.contains(&key);
                                    let can_remove =
                                        context::uninstallable(app, &self.uninstallers);
                                    response.context_menu(|ui| {
                                        if let Some(command) =
                                            app_menu(ui, app, is_pinned, true, can_remove)
                                        {
                                            actions.command = Some((index, command));
                                        }
                                    });
                                }
                                Item::PinFolder { name, apps } => {
                                    let icons: Vec<Option<egui::TextureHandle>> = apps
                                        .iter()
                                        .map(|&app| self.icons.get(&self.apps[app].key).cloned())
                                        .collect();
                                    let grouping = matches!(
                                        &self.drop_target,
                                        Some(DropTarget::Folder(target)) if target == name
                                    );
                                    let response = pin_folder_tile(
                                        ui,
                                        &theme,
                                        name,
                                        &icons,
                                        width,
                                        selected,
                                        grouping,
                                    );

                                    if response.hovered() {
                                        self.selected = position;
                                        self.scroll_to_selected = false;
                                    }
                                    if response.clicked() {
                                        let keys: Vec<String> = apps
                                            .iter()
                                            .map(|&app| self.apps[app].key.clone())
                                            .collect();
                                        actions.open_folder = Some((
                                            name.clone(),
                                            keys,
                                            response.rect.left_bottom(),
                                        ));
                                    }
                                    if selected && self.scroll_to_selected && !scrolled {
                                        response.scroll_to_me(Some(Align::Center));
                                        scrolled = true;
                                    }
                                    if self.drag_pin.is_some() && response.contains_pointer() {
                                        self.drop_target =
                                            Some(DropTarget::Folder(name.clone()));
                                    }
                                    if response.drag_stopped() {
                                        released = true;
                                    }
                                }
                                Item::Folder { .. } => {}
                                Item::Category { .. } => {}
                            }
                            position += 1;
                        }
                    });
                }

                if released {
                    self.finish_pin_drag();
                }
                if scrolled {
                    self.scroll_to_selected = false;
                }
            });
    }

    /// The flyout a pinned folder opens into.
    fn draw_folder_overlay(&mut self, ctx: &egui::Context) {
        let Some((title, keys)) = self.open_folder.clone() else {
            return;
        };

        let indices: Vec<usize> = keys
            .iter()
            .filter_map(|key| self.apps.iter().position(|app| &app.key == key))
            .collect();

        let theme = self.theme;
        let strong = FontFamily::Name("strong".into());
        let screen = ctx.screen_rect();
        // Start's small flyout suits a pin folder; a whole category needs a
        // wider grid with room for two-line names and a scrollbar.
        let cols = if indices.len() > 6 { 4 } else { 3 };
        let width = if cols == 4 { 432.0 } else { 324.0 };
        let origin = match self.folder_anchor {
            Some(anchor) => {
                let y = (anchor.y + 6.0)
                    .min(screen.bottom() - 260.0)
                    .max(screen.top() + 12.0);
                egui::pos2(
                    anchor
                        .x
                        .min(screen.right() - width - 12.0)
                        .max(screen.left() + 12.0),
                    y,
                )
            }
            None => egui::pos2(
                (screen.center().x - width * 0.5).max(screen.left() + 12.0),
                screen.top() + 140.0,
            ),
        };
        let max_h = (screen.bottom() - origin.y - 24.0).clamp(160.0, 520.0);

        let mut launch: Option<usize> = None;
        let mut command_choice: Option<(usize, AppCommand)> = None;
        let mut inside = Rect::NOTHING;

        egui::Area::new(Id::new("rostod_folder"))
            .order(egui::Order::Foreground)
            .fixed_pos(origin)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme.popup)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .show(ui, |ui| {
                        ui.set_min_width(width - 24.0);
                        ui.label(
                            RichText::new(title.clone())
                                .font(FontId::new(
                                    if cols == 4 { 15.0 } else { 12.5 },
                                    strong.clone(),
                                ))
                                .color(theme.text),
                        );
                        ui.add_space(4.0);

                        let tile =
                            (width - 24.0 - GAP * (cols as f32 - 1.0)) / cols as f32 - 1.0;
                        egui::ScrollArea::vertical()
                            .max_height(max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for chunk in indices.chunks(cols) {
                                    ui.horizontal(|ui| {
                                        for &index in chunk {
                                            let app = &self.apps[index];
                                            let icon = self.icons.get(&app.key).cloned();
                                            let response = pinned_tile(
                                                ui,
                                                &theme,
                                                app,
                                                icon.as_ref(),
                                                tile,
                                                false,
                                                false,
                                                false,
                                            );
                                            if response.clicked() {
                                                launch = Some(index);
                                            }
                                            let pinned = self.settings.is_pinned(&app.key);
                                            let can_remove =
                                                context::uninstallable(app, &self.uninstallers);
                                            response.context_menu(|ui| {
                                                if let Some(command) =
                                                    app_menu(ui, app, pinned, false, can_remove)
                                                {
                                                    command_choice = Some((index, command));
                                                }
                                            });
                                        }
                                    });
                                }
                            });
                        inside = ui.min_rect();
                    });
            });

        if let Some(index) = launch {
            self.pending_launch = Some(self.apps[index].key.clone());
            self.open_folder = None;
            return;
        }
        if let Some((index, command)) = command_choice {
            self.run_app_command(index, command);
            return;
        }

        // A click anywhere outside the flyout dismisses it, as in Start, but
        // not the click that opened it.
        if self.folder_opened.elapsed() > Duration::from_millis(150)
            && ctx.input(|input| input.pointer.any_pressed())
        {
            if let Some(pointer) = ctx.pointer_latest_pos() {
                if !inside.expand(6.0).contains(pointer) {
                    self.open_folder = None;
                }
            }
        }
    }

    /// The View: Category / Name grid / Name list dropdown.
    fn draw_view_menu(&mut self, ctx: &egui::Context) {
        if !self.view_menu_open {
            return;
        }

        let theme = self.theme;
        let screen = ctx.screen_rect();
        let mut chosen: Option<ViewMode> = None;
        let mut inside = Rect::NOTHING;
        let anchor = self.view_menu_anchor.unwrap_or_else(|| {
            egui::pos2(screen.right() - 24.0, screen.top() + 120.0)
        });

        egui::Area::new(Id::new("rostod_view_menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(anchor.x, anchor.y + 4.0))
            .pivot(Align2::RIGHT_TOP)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme.popup)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .show(ui, |ui| {
                        ui.set_min_width(150.0);
                        for mode in [ViewMode::Category, ViewMode::NameGrid, ViewMode::NameList] {
                            let active = self.settings.view == mode;
                            let label = RichText::new(mode.label()).size(12.5).color(if active {
                                theme.accent_fg()
                            } else {
                                theme.text
                            });
                            let button = egui::Button::new(label)
                                .frame(false)
                                .min_size(Vec2::new(140.0, 24.0));
                            if ui.add(button).clicked() {
                                chosen = Some(mode);
                            }
                        }
                        inside = ui.min_rect();
                    });
            });

        if let Some(mode) = chosen {
            self.set_view(mode);
            self.view_menu_open = false;
            return;
        }
        if self.view_menu_opened.elapsed() > Duration::from_millis(150)
            && ctx.input(|input| input.pointer.any_pressed())
        {
            if let Some(pointer) = ctx.pointer_latest_pos() {
                if !inside.expand(6.0).contains(pointer) {
                    self.view_menu_open = false;
                }
            }
        }
    }

    /// Preferences, opened from the footer's gear.
    /// Apply a pinned list exported from the Start menu.
    fn pump_sync(&mut self) {
        while let Ok(result) = self.sync_rx.try_recv() {
            match result {
                Some(entries) => self.pending_sync = Some(entries),
                None => {
                    self.sync_status =
                        Some("Could not read the Windows Start layout.".to_string())
                }
            }
        }

        if self.pending_sync.is_none() {
            return;
        }
        // Packaged pins need the UWP list, which arrives a moment after launch.
        if self.store_rx.is_some() {
            self.sync_status = Some("Reading Start…".to_string());
            return;
        }
        let entries = self.pending_sync.take().unwrap_or_default();
        let keys = sync::match_entries(&entries, &self.apps);
        self.settings.pins = keys.iter().cloned().map(Pin::App).collect();
        settings::save(&self.settings);
        self.sync_status = Some(format!(
            "Synced {} of {} pins from Start.",
            keys.len(),
            entries.len()
        ));
    }

    /// Read the Start layout on a thread; `Export-StartLayout` takes a moment.
    fn start_sync(&mut self, ctx: &egui::Context) {
        let tx = self.sync_tx.clone();
        let ctx = ctx.clone();
        self.sync_status = Some("Reading Start…".to_string());
        std::thread::spawn(move || {
            let _ = tx.send(sync::export_layout());
            ctx.request_repaint();
        });
    }

    /// The accent the user picked, if they did not leave it to Windows.
    fn accent_override(&self) -> Option<egui::Color32> {
        let hex = self.settings.accent.as_deref()?;
        let value = u32::from_str_radix(hex.trim_start_matches('#'), 16).ok()?;
        Some(egui::Color32::from_rgb(
            (value >> 16) as u8,
            (value >> 8) as u8,
            value as u8,
        ))
    }

    /// Register whatever shortcut the settings now hold, keeping the old one
    /// registered if the new one is refused.
    fn apply_hotkey(&mut self) -> bool {
        let Some(manager) = self._hotkey_manager.as_ref() else {
            return false;
        };
        let Some(fresh) = hotkey_from_text(&self.settings.hotkey) else {
            return false;
        };
        if self.hotkey == Some(fresh) {
            self.hotkey_ok = true;
            return true;
        }
        match manager.register(fresh) {
            Ok(()) => {
                if let Some(old) = self.hotkey.replace(fresh) {
                    let _ = manager.unregister(old);
                }
                self.hotkey_ok = true;
                true
            }
            Err(_) => {
                self.hotkey_ok = false;
                false
            }
        }
    }

    /// Preferences, opened from the footer's gear.
    fn draw_preferences(&mut self, ctx: &egui::Context) {
        if !self.preferences_open {
            return;
        }

        let theme = self.theme;
        let strong = FontFamily::Name("strong".into());
        let screen = ctx.screen_rect();
        let width = 372.0;
        let nav_w = 104.0;
        let content_w = width - nav_w - 10.0;
        let body_h = (screen.height() * 0.62).clamp(200.0, 420.0);
        let mut page = self.pref_page;
        let mut view = self.settings.view;
        let mut theme_mode = self.settings.theme;
        let mut accent = self.settings.accent.clone();
        let mut hotkey_choice = self.settings.hotkey.clone();
        let mut start_at_login = self.start_at_login;
        let mut expanded: Option<bool> = None;
        let mut sync_requested = false;
        let mut quit_requested = false;
        let mut close_requested = false;
        let mut inside = Rect::NOTHING;
        let mut anchor = self.settings.anchor;
        let mut monitor_choice = self.settings.monitor.clone();
        let monitor_label = match &monitor_choice {
            MonitorChoice::Primary => "Primary display".to_string(),
            MonitorChoice::Cursor => "Follow the cursor".to_string(),
            MonitorChoice::Device(device) => self
                .monitors
                .iter()
                .find(|monitor| monitor.device.eq_ignore_ascii_case(device))
                .map(|monitor| monitor.label())
                .unwrap_or_else(|| device.clone()),
        };

        egui::Area::new(Id::new("rostod_preferences"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(screen.right() - 20.0, screen.bottom() - 44.0))
            .pivot(Align2::RIGHT_BOTTOM)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme.popup)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::same(12.0))
                    .show(ui, |ui| {
                        ui.set_width(width);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Preferences")
                                    .font(FontId::new(13.5, strong.clone()))
                                    .color(theme.text),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if close_button(ui, &theme).clicked() {
                                    close_requested = true;
                                }
                            });
                        });

                        ui.add_space(10.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width(nav_w);
                                for option in PrefPage::ALL {
                                    let active = option == page;
                                    if nav_item(ui, &theme, option.label(), active).clicked() {
                                        page = option;
                                    }
                                    ui.add_space(2.0);
                                }
                            });
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.set_width(content_w);
                                egui::ScrollArea::vertical()
                                    .max_height(body_h)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        match page {
                                            PrefPage::General => {
                                pref_section(ui, &theme, &strong, "Appearance", true);
                                pref_row(ui, &theme, "Start view", |ui| {
                                    egui::ComboBox::from_id_salt("rostod_view")
                                        .selected_text(RichText::new(view.label()).size(12.0))
                                        .width(124.0)
                                        .show_ui(ui, |ui| {
                                            for mode in [
                                                ViewMode::Category,
                                                ViewMode::NameGrid,
                                                ViewMode::NameList,
                                            ] {
                                                ui.selectable_value(&mut view, mode, mode.label());
                                            }
                                        });
                                });
                                ui.add_space(8.0);

                                let mut show_all = self.settings.pins_expanded;
                                if ui
                                    .checkbox(
                                        &mut show_all,
                                        RichText::new("Show all pins by default")
                                            .size(12.0)
                                            .color(theme.text),
                                    )
                                    .changed()
                                {
                                    expanded = Some(show_all);
                                }

                                pref_section(ui, &theme, &strong, "Placement", false);
                                pref_row(ui, &theme, "Position", |ui| {
                                    egui::ComboBox::from_id_salt("rostod_anchor")
                                        .selected_text(RichText::new(anchor.label()).size(12.0))
                                        .width(124.0)
                                        .show_ui(ui, |ui| {
                                            for option in Anchor::ALL {
                                                ui.selectable_value(
                                                    &mut anchor,
                                                    option,
                                                    option.label(),
                                                );
                                            }
                                        });
                                });
                                ui.add_space(6.0);
                                pref_row(ui, &theme, "Monitor", |ui| {
                                    egui::ComboBox::from_id_salt("rostod_monitor")
                                        .selected_text(RichText::new(monitor_label.clone()).size(12.0))
                                        .width(124.0)
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                &mut monitor_choice,
                                                MonitorChoice::Primary,
                                                "Primary display",
                                            );
                                            ui.selectable_value(
                                                &mut monitor_choice,
                                                MonitorChoice::Cursor,
                                                "Follow the cursor",
                                            );
                                            for monitor in &self.monitors {
                                                ui.selectable_value(
                                                    &mut monitor_choice,
                                                    MonitorChoice::Device(
                                                        monitor.device.clone(),
                                                    ),
                                                    monitor.label(),
                                                );
                                            }
                                        });
                                });

                                pref_section(ui, &theme, &strong, "Windows Start", false);
                                pref_row(ui, &theme, "Pinned list", |ui| {
                                    let sync = ui.add(
                                        egui::Button::new(
                                            RichText::new("Sync from Start")
                                                .size(12.0)
                                                .color(theme.text),
                                        )
                                        .fill(theme.surface)
                                        .stroke(Stroke::new(1.0_f32, theme.border))
                                        .rounding(Rounding::same(6.0))
                                        .min_size(Vec2::new(0.0, 24.0)),
                                    );
                                    if sync.clicked() {
                                        sync_requested = true;
                                    }
                                });
                                if let Some(status) = &self.sync_status {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(status).size(11.0).color(theme.dim));
                                }
                                            }
                                            PrefPage::Themes => {
                                                themes_page(
                                                    ui,
                                                    &theme,
                                                    &strong,
                                                    &mut theme_mode,
                                                    &mut accent,
                                                );
                                            }
                                            PrefPage::Startup => {
                                                startup_page(
                                                    ui,
                                                    &theme,
                                                    &strong,
                                                    &mut start_at_login,
                                                    self.startup_note.as_deref(),
                                                );
                                            }
                                            PrefPage::Keys => {
                                                keys_page(
                                                    ui,
                                                    &theme,
                                                    &strong,
                                                    &mut hotkey_choice,
                                                    self.hotkey_ok,
                                                    &mut self.recording_hotkey,
                                                    &mut self.hotkey_note,
                                                );
                                            }
                                        }
                                    });
                            });
                        });

                        ui.add_space(10.0);
                        let hairline = ui.max_rect();
                        ui.painter().hline(
                            egui::Rangef::new(hairline.left(), hairline.right()),
                            ui.cursor().top(),
                            Stroke::new(1.0_f32, theme.border),
                        );
                        ui.add_space(8.0);

                        let theme_line = format!(
                            "{} theme · accent #{:02X}{:02X}{:02X}",
                            if theme.dark { "Dark" } else { "Light" },
                            theme.accent.r(),
                            theme.accent.g(),
                            theme.accent.b()
                        );
                        ui.label(RichText::new(theme_line).size(11.0).color(theme.dim));
                        ui.add_space(8.0);

                        let quit = ui.add_sized(
                            [width, 24.0],
                            egui::Button::new(
                                RichText::new("Quit Rostod").size(12.0).color(theme.text),
                            )
                            .fill(theme.surface)
                            .stroke(Stroke::new(1.0_f32, theme.border))
                            .rounding(Rounding::same(6.0)),
                        );
                        if quit.clicked() {
                            quit_requested = true;
                        }

                        inside = ui.min_rect();
                    });
            });

        if page != self.pref_page {
            self.pref_page = page;
            if page == PrefPage::Startup {
                self.start_at_login = startup::current();
            }
        }
        if close_requested {
            self.preferences_open = false;
        }
        if quit_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if sync_requested {
            self.start_sync(ctx);
        }
        if view != self.settings.view {
            self.set_view(view);
        }
        if let Some(value) = expanded {
            self.settings.pins_expanded = value;
            settings::save(&self.settings);
        }
        if anchor != self.settings.anchor || monitor_choice != self.settings.monitor {
            self.settings.anchor = anchor;
            self.settings.monitor = monitor_choice;
            settings::save(&self.settings);
            self.place(ctx);
            self.reposition_at = Some(Instant::now() + Duration::from_millis(300));
        }
        if theme_mode != self.settings.theme || accent != self.settings.accent {
            self.settings.theme = theme_mode;
            self.settings.accent = accent;
            settings::save(&self.settings);
            self.refresh_theme(ctx, true);
            self.theme.apply(ctx);
        }
        if start_at_login != self.start_at_login {
            self.start_at_login = start_at_login;
            self.startup_note = None;
            if let Err(error) = startup::set(self.start_at_login) {
                self.start_at_login = startup::current();
                self.startup_note =
                    Some(format!("Windows would not change the sign-in entry ({error})."));
            }
        }
        if hotkey_choice != self.settings.hotkey {
            let previous = self.settings.hotkey.clone();
            self.settings.hotkey = hotkey_choice;
            if self.apply_hotkey() {
                settings::save(&self.settings);
                self.hotkey_note = None;
            } else {
                // Keep the shortcut that works rather than saving one that does not.
                self.settings.hotkey = previous;
                self.hotkey_ok = self.hotkey.is_some();
                self.hotkey_note = Some("That combination is taken by another app.".to_string());
            }
        }
        if self.recording_hotkey {
            // The panel must not act on the keys being recorded, and the search
            // field must not swallow them either.
            self.search_focused = false;
            ctx.memory_mut(|memory| memory.stop_text_input());
        }
        if self.preferences_opened.elapsed() > Duration::from_millis(150)
            && ctx.input(|input| input.pointer.any_pressed())
        {
            if let Some(pointer) = ctx.pointer_latest_pos() {
                if !inside.expand(6.0).contains(pointer) {
                    self.preferences_open = false;
                }
            }
        }
    }

    /// The letter grid the Start menu's All list opens from a letter heading.
    fn draw_letter_panel(&mut self, ctx: &egui::Context) {
        if !self.letter_panel {
            return;
        }

        let theme = self.theme;
        let screen = ctx.screen_rect();
        let mut chosen: Option<char> = None;

        egui::Area::new(Id::new("rostod_letters"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(screen.right() - 300.0, screen.top() + 150.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme.popup)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .show(ui, |ui| {
                        ui.set_min_width(240.0);
                        let letters: Vec<char> = std::iter::once('#')
                            .chain('A'..='Z')
                            .collect();
                        egui::Grid::new("rostod_letter_grid")
                            .spacing(Vec2::new(4.0, 4.0))
                            .show(ui, |ui| {
                                for (index, letter) in letters.iter().enumerate() {
                                    let button = egui::Button::new(
                                        RichText::new(letter.to_string())
                                            .size(12.0)
                                            .color(theme.text),
                                    )
                                    .min_size(Vec2::new(26.0, 24.0));
                                    if ui.add(button).clicked() {
                                        chosen = Some(*letter);
                                    }
                                    if (index + 1) % 7 == 0 {
                                        ui.end_row();
                                    }
                                }
                            });
                    });
            });

        if let Some(letter) = chosen {
            self.scroll_to_letter = Some(letter);
            self.scroll_to_selected = false;
            self.letter_panel = false;
        }
    }

}

impl eframe::App for RostodApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.egui_ctx = ctx.clone();
        if self.start_hidden {
            // Started at sign-in: sit in the tray until summoned.
            self.start_hidden = false;
            self.hide(ctx);
        }
        self.pump_store_apps();
        self.pump_uninstallers();
        self.refresh_apps_if_changed();
        self.pump_rescan();
        self.pump_icons();
        // Keep looking while the panel is open, not only when it is summoned.
        ctx.request_repaint_after(Duration::from_secs(2));
        self.pump_sync();
        if !self.tray_tried {
            self.tray_tried = true;
            self._tray = tray::install(ctx.clone(), self.show_requested.clone(), self.theme.accent);
        }
        self.pump_hotkey(ctx);
        self.refresh_theme(ctx, false);
        if !self.positioned {
            self.place(ctx);
        }
        if let Some(at) = self.reposition_at {
            if Instant::now() >= at {
                self.reposition_at = None;
                self.place(ctx);
            }
        }
        self.handle_focus(ctx);

        let results = self.results();
        let query_active = !self.query.trim().is_empty();
        let pinned = self.pinned_cells();
        let plan = Plan::build(
            &results,
            &self.apps,
            self.settings.view,
            &pinned,
            self.settings.pins_expanded,
            &self.folders_expanded,
            query_active,
        );
        if self.selected >= plan.len() {
            self.selected = plan.len().saturating_sub(1);
        }

        self.handle_keys(ctx, &plan);
        self.draw(ctx, &plan);

        if let Some(key) = self.pending_launch.take() {
            // The list may have been rebuilt since the click, so look the app up
            // by its stable key rather than trusting the old position.
            if let Some(index) = self.apps.iter().position(|app| app.key == key) {
                let _ = apps::launch(&self.apps[index]);
            }
            self.hide(ctx);
        }

        // Keeps the theme in sync with Windows while the menu is open.
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

fn app_tile(
    ui: &mut egui::Ui,
    theme: &Theme,
    app: &AppEntry,
    icon: Option<&egui::TextureHandle>,
    width: f32,
    height: f32,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let rounding = Rounding::same(6.0);
    let painter = ui.painter();

    if selected {
        painter.rect_filled(rect, rounding, theme.selection_fill());
        painter.rect_stroke(rect, rounding, theme.selection_stroke());
    } else if response.hovered() {
        painter.rect_filled(rect, rounding, theme.hover);
    }

    let icon_size = (height * 0.6).max(18.0);
    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.left() + 15.0 + icon_size * 0.5, rect.center().y),
        Vec2::splat(icon_size),
    );
    draw_icon(painter, theme, app, icon, icon_rect, icon_size);

    let text_x = icon_rect.right() + 11.0;
    let budget = ((rect.right() - text_x - 10.0) / 6.9).max(4.0) as usize;
    painter.text(
        egui::pos2(text_x, rect.center().y),
        Align2::LEFT_CENTER,
        shorten(&app.name, budget),
        FontId::proportional(13.5),
        theme.text,
    );

    response
}

/// Pinned apps sit in a grid of vertical tiles, icon above label.
fn pinned_tile(
    ui: &mut egui::Ui,
    theme: &Theme,
    app: &AppEntry,
    icon: Option<&egui::TextureHandle>,
    width: f32,
    selected: bool,
    dragging: bool,
    grouping: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, PIN_H), Sense::click_and_drag());
    let rounding = Rounding::same(6.0);
    let painter = ui.painter();

    if dragging || grouping {
        // Outlined while lifted, and when it would swallow the pin on drop.
        painter.rect_filled(rect, rounding, theme.selection_fill());
        painter.rect_stroke(rect, rounding, theme.selection_stroke());
    } else if selected {
        painter.rect_filled(rect, rounding, theme.selection_fill());
        painter.rect_stroke(rect, rounding, theme.selection_stroke());
    } else if response.hovered() {
        painter.rect_filled(rect, rounding, theme.hover);
    }

    let icon_size = 32.0;
    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.center().x, rect.top() + 14.0 + icon_size * 0.5),
        Vec2::splat(icon_size),
    );
    draw_icon(painter, theme, app, icon, icon_rect, icon_size);

    let lines = wrap_label(&app.name, width, 2);
    let first = rect.bottom() - 16.0 - (lines.len().saturating_sub(1) as f32) * 16.0;
    for (index, line) in lines.iter().enumerate() {
        painter.text(
            egui::pos2(rect.center().x, first + index as f32 * 16.0),
            Align2::CENTER_CENTER,
            line,
            FontId::proportional(12.5),
            theme.text,
        );
    }

    response
}

fn draw_icon(
    painter: &egui::Painter,
    theme: &Theme,
    app: &AppEntry,
    icon: Option<&egui::TextureHandle>,
    icon_rect: Rect,
    icon_size: f32,
) {
    match icon {
        Some(texture) => {
            painter.image(
                texture.id(),
                icon_rect,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => {
            // Placeholder until the icon worker delivers the real one.
            painter.rect_filled(icon_rect, Rounding::same(6.0), theme.accent_alpha(38));
            let initial = app
                .name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "?".to_string());
            painter.text(
                icon_rect.center(),
                Align2::CENTER_CENTER,
                initial,
                FontId::proportional(icon_size * 0.5),
                theme.accent_fg(),
            );
        }
    }
}

/// A pinned folder: a 2x2 preview of its apps above the folder name.
fn pin_folder_tile(
    ui: &mut egui::Ui,
    theme: &Theme,
    name: &str,
    icons: &[Option<egui::TextureHandle>],
    width: f32,
    selected: bool,
    grouping: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, PIN_H), Sense::click_and_drag());
    let rounding = Rounding::same(6.0);
    let painter = ui.painter();

    if selected || grouping {
        painter.rect_filled(rect, rounding, theme.selection_fill());
        painter.rect_stroke(rect, rounding, theme.selection_stroke());
    } else if response.hovered() {
        painter.rect_filled(rect, rounding, theme.hover);
    }

    let cell = 17.0;
    let gap = 4.0;
    let block = cell * 2.0 + gap;
    let left = rect.center().x - block * 0.5;
    let top = rect.top() + 10.0;
    for slot in 0..4 {
        let cell_rect = Rect::from_min_size(
            egui::pos2(
                left + (slot % 2) as f32 * (cell + gap),
                top + (slot / 2) as f32 * (cell + gap),
            ),
            Vec2::splat(cell),
        );
        match icons.get(slot).and_then(|icon| icon.as_ref()) {
            Some(texture) => {
                painter.image(
                    texture.id(),
                    cell_rect,
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            None => {
                painter.rect_filled(cell_rect, Rounding::same(3.0), theme.accent_alpha(28));
            }
        }
    }

    let budget = (width / 6.4).max(4.0) as usize;
    painter.text(
        egui::pos2(rect.center().x, rect.bottom() - 14.0),
        Align2::CENTER_CENTER,
        shorten(name, budget),
        FontId::proportional(12.0),
        theme.text,
    );

    response
}

/// A Start Menu folder, collapsed or expanded, with its app count.
fn folder_tile(
    ui: &mut egui::Ui,
    theme: &Theme,
    name: &str,
    count: usize,
    expanded: bool,
    width: f32,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, LIST_H), Sense::click());
    let rounding = Rounding::same(6.0);
    let painter = ui.painter();

    if selected {
        painter.rect_filled(rect, rounding, theme.selection_fill());
        painter.rect_stroke(rect, rounding, theme.selection_stroke());
    } else if response.hovered() {
        painter.rect_filled(rect, rounding, theme.hover);
    }

    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.left() + 27.0, rect.center().y),
        Vec2::splat(24.0),
    );
    painter.rect_filled(icon_rect, Rounding::same(5.0), theme.accent_alpha(34));
    painter.text(
        icon_rect.center(),
        Align2::CENTER_CENTER,
        if expanded { "▼" } else { "▶" },
        FontId::proportional(9.0),
        theme.accent_fg(),
    );

    let text_x = icon_rect.right() + 11.0;
    let budget = ((rect.right() - text_x - 40.0) / 6.9).max(4.0) as usize;
    painter.text(
        egui::pos2(text_x, rect.center().y),
        Align2::LEFT_CENTER,
        shorten(name, budget),
        FontId::proportional(13.5),
        theme.text,
    );
    painter.text(
        egui::pos2(rect.right() - 12.0, rect.center().y),
        Align2::RIGHT_CENTER,
        format!("{count}"),
        FontId::proportional(11.0),
        theme.dim,
    );

    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::Target;

    fn app(name: &str) -> AppEntry {
        AppEntry {
            name: name.to_string(),
            key: name.to_string(),
            folder: None,
            target: Target::Aumid(name.to_string()),
        }
    }

    fn in_folder(name: &str, folder: &str) -> AppEntry {
        AppEntry {
            folder: Some(folder.to_string()),
            ..app(name)
        }
    }

    fn pressed(ctrl: bool, alt: bool, shift: bool) -> egui::Modifiers {
        egui::Modifiers {
            alt,
            ctrl,
            shift,
            mac_cmd: false,
            command: ctrl,
        }
    }

    #[test]
    fn a_captured_press_becomes_a_registrable_shortcut() {
        let text = hotkey_text(&pressed(true, true, false), egui::Key::R).unwrap();
        assert_eq!(text, "ctrl+alt+r");
        assert!(hotkey_from_text(&text).is_some());
        assert_eq!(pretty_hotkey(&text), "Ctrl + Alt + R");

        for key in [
            egui::Key::Space,
            egui::Key::Enter,
            egui::Key::Tab,
            egui::Key::Num0,
            egui::Key::Num9,
            egui::Key::F1,
            egui::Key::F12,
        ] {
            let text = hotkey_text(&pressed(true, false, true), key).unwrap();
            assert!(text.starts_with("ctrl+shift+"), "{text}");
            assert!(hotkey_from_text(&text).is_some(), "{text}");
        }
    }

    #[test]
    fn a_press_without_ctrl_or_alt_is_refused() {
        assert!(hotkey_text(&pressed(false, false, false), egui::Key::R).is_none());
        assert!(hotkey_text(&pressed(false, false, true), egui::Key::R).is_none());
        assert!(hotkey_text(&pressed(true, true, false), egui::Key::ArrowDown).is_none());
    }

    fn headers(plan: &Plan) -> Vec<String> {
        plan.rows
            .iter()
            .filter_map(|row| row.header.as_ref().map(|header| header.text().to_string()))
            .collect()
    }

    fn build(apps: &[AppEntry], mode: ViewMode) -> Plan {
        let results: Vec<usize> = (0..apps.len()).collect();
        Plan::build(
            &results,
            apps,
            mode,
            &[],
            false,
            &HashSet::new(),
            false,
        )
    }

    fn names(plan: &Plan, apps: &[AppEntry]) -> Vec<String> {
        (0..plan.len())
            .filter_map(|position| match plan.item_at(position) {
                Some(Item::App(index)) => Some(apps[*index].name.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn list_mode_puts_a_header_before_each_letter() {
        let apps = vec![
            app("Zebra"),
            app("apple"),
            app("7-Zip"),
            app("Banana"),
            app("Adua"),
        ];
        let plan = build(&apps, ViewMode::NameList);

        assert_eq!(headers(&plan), vec!["#", "A", "B", "Z"]);
        assert_eq!(
            names(&plan, &apps),
            vec!["7-Zip", "Adua", "apple", "Banana", "Zebra"]
        );
    }

    #[test]
    fn list_mode_navigation_skips_headers() {
        let apps = vec![app("Alpha"), app("Beta"), app("Bravo"), app("Charlie")];
        let plan = build(&apps, ViewMode::NameList);

        // Down from Alpha lands on Beta, not on the "B" header row.
        let next = plan.vertical(0, 1);
        assert_eq!(apps[plan.app_at_for_test(next)].name, "Beta");
        let third = plan.vertical(next, 1);
        assert_eq!(apps[plan.app_at_for_test(third)].name, "Bravo");
    }

    #[test]
    fn category_groups_need_three_apps_and_the_rest_go_to_other() {
        let apps = vec![
            app("Visual Studio Code"),
            app("Android Studio"),
            app("Docker Desktop"),
            app("VLC media player"),
        ];
        let plan = build(&apps, ViewMode::Category);

        // Media has a single app, so it is folded into Other. Each group is a
        // card whose 2x2 preview holds up to four apps.
        let cards: Vec<(&str, usize)> = (0..plan.len())
            .filter_map(|position| match plan.item_at(position) {
                Some(Item::Category { name, apps }) => Some((name.as_str(), apps.len())),
                _ => None,
            })
            .collect();
        assert_eq!(cards, vec![("Developer", 3), ("Other", 1)]);
    }

    #[test]
    fn pinned_rows_are_separate_from_the_scrolling_list() {
        let apps = vec![app("Alpha"), app("Beta"), app("Gamma"), app("Delta")];
        let results: Vec<usize> = (0..apps.len()).collect();
        let pinned = vec![PinCell::App(2), PinCell::App(0)];
        let plan = Plan::build(
            &results,
            &apps,
            ViewMode::NameGrid,
            &pinned,
            false,
            &HashSet::new(),
            false,
        );

        // Pinned header + one grid row are fixed; the rest scrolls.
        assert_eq!(plan.pinned_rows, 2);
        assert_eq!(plan.len(), 6);
    }

    #[test]
    fn a_pinned_folder_takes_one_grid_slot() {
        let apps = vec![app("Alpha"), app("Beta"), app("Gamma")];
        let results: Vec<usize> = (0..apps.len()).collect();
        let pinned = vec![
            PinCell::App(0),
            PinCell::Folder {
                name: "Folder".to_string(),
                apps: vec![1, 2],
            },
        ];
        let plan = Plan::build(
            &results,
            &apps,
            ViewMode::NameGrid,
            &pinned,
            false,
            &HashSet::new(),
            false,
        );

        // Header + one row; the two apps inside the folder do not each take a
        // slot of their own.
        assert_eq!(plan.pinned_rows, 2);
        assert!(matches!(plan.item_at(1), Some(Item::PinFolder { .. })));
        assert_eq!(plan.len(), 5);
    }

    #[test]
    fn list_mode_keeps_folders_with_several_apps() {
        let apps = vec![
            app("Alpha"),
            in_folder("Windows Tools A", "Windows Tools"),
            in_folder("Windows Tools B", "Windows Tools"),
        ];
        let plan = build(&apps, ViewMode::NameList);

        assert_eq!(headers(&plan), vec!["A", "W"]);
        assert!(matches!(plan.item_at(0), Some(Item::App(_))));
        match plan.item_at(1) {
            Some(Item::Folder { name, count, expanded }) => {
                assert_eq!(name, "Windows Tools");
                assert_eq!(*count, 2);
                assert!(!expanded);
            }
            _ => panic!("expected a folder row"),
        }
        // Collapsed folders hide their apps.
        assert_eq!(names(&plan, &apps), vec!["Alpha"]);
    }
}

impl Plan {
    /// Test helper: the app index at a position.
    #[cfg(test)]
    fn app_at_for_test(&self, position: usize) -> usize {
        match self.item_at(position) {
            Some(Item::App(index)) => *index,
            _ => panic!("expected an app at {position}"),
        }
    }
}

/// Wrap a tile label into at most `max_lines` centred lines, ellipsizing the
/// last one when the name is longer.
fn wrap_label(name: &str, width: f32, max_lines: usize) -> Vec<String> {
    let budget = ((width - 4.0) / 6.4).max(6.0) as usize;
    let words: Vec<&str> = name.split_whitespace().collect();
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();

    for (index, word) in words.iter().enumerate() {
        if lines.len() + 1 >= max_lines {
            // Fold everything left into the final line and clip it.
            let rest = words[index..].join(" ");
            current = if current.is_empty() {
                rest
            } else {
                format!("{current} {rest}")
            };
            lines.push(shorten(&current, budget));
            return lines;
        }

        let candidate = if current.is_empty() {
            (*word).to_string()
        } else {
            format!("{current} {word}")
        };
        if candidate.chars().count() <= budget {
            current = candidate;
        } else {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            current = (*word).to_string();
        }
    }

    if !current.is_empty() {
        lines.push(if current.chars().count() <= budget {
            current
        } else {
            shorten(&current, budget)
        });
    }
    if lines.is_empty() {
        lines.push(shorten(name, budget));
    }
    lines
}

/// A category card: a rounded panel with a 2x2 preview, name underneath.
fn category_card(
    ui: &mut egui::Ui,
    theme: &Theme,
    name: &str,
    icons: &[Option<egui::TextureHandle>],
    width: f32,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, CARD_H), Sense::click());
    let label_h = 24.0;
    let card = Rect::from_min_max(
        rect.min,
        egui::pos2(rect.max.x, (rect.max.y - label_h).max(rect.min.y + 20.0)),
    );
    let rounding = Rounding::same(8.0);
    let painter = ui.painter();

    let fill = if selected {
        theme.selection_fill()
    } else if response.hovered() {
        theme.hover
    } else {
        theme.surface
    };
    painter.rect_filled(card, rounding, fill);
    painter.rect_stroke(card, rounding, Stroke::new(1.0_f32, theme.border));

    let icon = 30.0;
    let gap = 14.0;
    let block = icon * 2.0 + gap;
    let left = card.center().x - block * 0.5;
    let top = card.center().y - block * 0.5;
    for slot in 0..4 {
        let cell = Rect::from_min_size(
            egui::pos2(
                left + (slot % 2) as f32 * (icon + gap),
                top + (slot / 2) as f32 * (icon + gap),
            ),
            Vec2::splat(icon),
        );
        match icons.get(slot).and_then(|icon| icon.as_ref()) {
            Some(texture) => {
                painter.image(
                    texture.id(),
                    cell,
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            None => {
                painter.rect_filled(cell, Rounding::same(4.0), theme.accent_alpha(22));
            }
        }
    }

    let budget = (width / 6.6).max(6.0) as usize;
    painter.text(
        egui::pos2(rect.center().x, rect.max.y - 11.0),
        Align2::CENTER_CENTER,
        shorten(name, budget),
        FontId::proportional(12.5),
        theme.text,
    );

    response
}

/// Register the saved summon shortcut, reporting whether it took.
fn register_hotkey(text: &str) -> (Option<GlobalHotKeyManager>, Option<HotKey>, bool) {
    let manager = GlobalHotKeyManager::new().ok();
    let Some(hotkey) = hotkey_from_text(text) else {
        return (manager, None, false);
    };
    let ok = match manager.as_ref() {
        Some(manager) => manager.register(hotkey).is_ok(),
        None => false,
    };
    (manager, Some(hotkey), ok)
}

/// Parse `ctrl+alt+space` into a global hotkey.
fn hotkey_from_text(text: &str) -> Option<HotKey> {
    let mut modifiers = Modifiers::empty();
    let mut code = None;
    for part in text.split('+') {
        match part.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= Modifiers::CONTROL,
            "alt" => modifiers |= Modifiers::ALT,
            "shift" => modifiers |= Modifiers::SHIFT,
            "win" | "super" | "meta" => modifiers |= Modifiers::SUPER,
            other => code = code_for(other),
        }
    }
    Some(HotKey::new(Some(modifiers), code?))
}

/// `Ctrl + Alt + Space` from `ctrl+alt+space`.
fn pretty_hotkey(text: &str) -> String {
    text.split('+')
        .map(|part| {
            let part = part.trim();
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn code_for(name: &str) -> Option<Code> {
    use Code::*;
    Some(match name {
        "space" => Space,
        "enter" => Enter,
        "tab" => Tab,
        "escape" => Escape,
        "a" => KeyA,
        "b" => KeyB,
        "c" => KeyC,
        "d" => KeyD,
        "e" => KeyE,
        "f" => KeyF,
        "g" => KeyG,
        "h" => KeyH,
        "i" => KeyI,
        "j" => KeyJ,
        "k" => KeyK,
        "l" => KeyL,
        "m" => KeyM,
        "n" => KeyN,
        "o" => KeyO,
        "p" => KeyP,
        "q" => KeyQ,
        "r" => KeyR,
        "s" => KeyS,
        "t" => KeyT,
        "u" => KeyU,
        "v" => KeyV,
        "w" => KeyW,
        "x" => KeyX,
        "y" => KeyY,
        "z" => KeyZ,
        "0" => Digit0,
        "1" => Digit1,
        "2" => Digit2,
        "3" => Digit3,
        "4" => Digit4,
        "5" => Digit5,
        "6" => Digit6,
        "7" => Digit7,
        "8" => Digit8,
        "9" => Digit9,
        "f1" => F1,
        "f2" => F2,
        "f3" => F3,
        "f4" => F4,
        "f5" => F5,
        "f6" => F6,
        "f7" => F7,
        "f8" => F8,
        "f9" => F9,
        "f10" => F10,
        "f11" => F11,
        "f12" => F12,
        _ => return None,
    })
}

/// `ctrl+alt+r` from a captured press, when it can be a global shortcut.
fn hotkey_text(modifiers: &egui::Modifiers, key: egui::Key) -> Option<String> {
    // Without Ctrl or Alt a global shortcut would swallow ordinary typing.
    if !(modifiers.ctrl || modifiers.alt) {
        return None;
    }
    let name = hotkey_key_name(key)?;
    let mut parts = Vec::with_capacity(4);
    if modifiers.ctrl {
        parts.push("ctrl");
    }
    if modifiers.alt {
        parts.push("alt");
    }
    if modifiers.shift {
        parts.push("shift");
    }
    parts.push(name);
    Some(parts.join("+"))
}

/// The name `code_for` and `hotkey_from_text` know a key by, if any.
fn hotkey_key_name(key: egui::Key) -> Option<&'static str> {
    use egui::Key;
    Some(match key {
        Key::Space => "space",
        Key::Enter => "enter",
        Key::Tab => "tab",
        Key::A => "a",
        Key::B => "b",
        Key::C => "c",
        Key::D => "d",
        Key::E => "e",
        Key::F => "f",
        Key::G => "g",
        Key::H => "h",
        Key::I => "i",
        Key::J => "j",
        Key::K => "k",
        Key::L => "l",
        Key::M => "m",
        Key::N => "n",
        Key::O => "o",
        Key::P => "p",
        Key::Q => "q",
        Key::R => "r",
        Key::S => "s",
        Key::T => "t",
        Key::U => "u",
        Key::V => "v",
        Key::W => "w",
        Key::X => "x",
        Key::Y => "y",
        Key::Z => "z",
        Key::Num0 => "0",
        Key::Num1 => "1",
        Key::Num2 => "2",
        Key::Num3 => "3",
        Key::Num4 => "4",
        Key::Num5 => "5",
        Key::Num6 => "6",
        Key::Num7 => "7",
        Key::Num8 => "8",
        Key::Num9 => "9",
        Key::F1 => "f1",
        Key::F2 => "f2",
        Key::F3 => "f3",
        Key::F4 => "f4",
        Key::F5 => "f5",
        Key::F6 => "f6",
        Key::F7 => "f7",
        Key::F8 => "f8",
        Key::F9 => "f9",
        Key::F10 => "f10",
        Key::F11 => "f11",
        Key::F12 => "f12",
        _ => return None,
    })
}

/// The Themes page: light/dark override plus accent swatches.
fn themes_page(
    ui: &mut egui::Ui,
    theme: &Theme,
    strong: &FontFamily,
    mode: &mut ThemeMode,
    accent: &mut Option<String>,
) {
    pref_section(ui, theme, strong, "Theme", true);
    pref_row(ui, theme, "Mode", |ui| {
        egui::ComboBox::from_id_salt("rostod_theme_mode")
            .selected_text(RichText::new(mode.label()).size(12.0))
            .width(124.0)
            .show_ui(ui, |ui| {
                for option in ThemeMode::ALL {
                    ui.selectable_value(mode, option, option.label());
                }
            });
    });

    ui.add_space(10.0);
    pref_row(ui, theme, "Accent colour", |ui| {
        let automatic = accent.is_none();
        let chip = ui.add(
            egui::Button::new(RichText::new("Windows").size(11.0).color(theme.text))
                .fill(if automatic {
                    theme.selection_fill()
                } else {
                    Color32::TRANSPARENT
                })
                .stroke(Stroke::new(
                    1.0_f32,
                    if automatic { theme.accent } else { theme.border },
                ))
                .rounding(Rounding::same(10.0))
                .min_size(Vec2::new(0.0, 20.0)),
        );
        if chip.clicked() {
            *accent = None;
        }
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        for (hex, red, green, blue) in ACCENTS {
            let colour = Color32::from_rgb(red, green, blue);
            if accent_swatch(ui, theme, colour, accent.as_deref() == Some(hex)).clicked() {
                *accent = Some(hex.to_string());
            }
        }
    });

    ui.add_space(6.0);
    ui.label(
        RichText::new("Windows follows your system accent colour.")
            .size(10.5)
            .color(theme.dim),
    );
}

/// The Startup page: whether Rostod comes back with Windows.
fn startup_page(
    ui: &mut egui::Ui,
    theme: &Theme,
    strong: &FontFamily,
    on: &mut bool,
    note: Option<&str>,
) {
    pref_section(ui, theme, strong, "Windows", true);
    pref_row(ui, theme, "Launch at sign-in", |ui| {
        ui.checkbox(on, RichText::new(""));
    });
    ui.add_space(4.0);
    ui.label(
        RichText::new(if *on {
            "Rostod waits in the tray; press the shortcut to open it."
        } else {
            "Rostod opens only when you start it yourself."
        })
        .size(10.5)
        .color(theme.dim),
    );
    if let Some(note) = note {
        ui.add_space(4.0);
        ui.label(RichText::new(note).size(10.5).color(theme.dim));
    }
}

/// The Key bindings page: the summon shortcut and what the keys do.
fn keys_page(
    ui: &mut egui::Ui,
    theme: &Theme,
    strong: &FontFamily,
    hotkey: &mut String,
    registered: bool,
    recording: &mut bool,
    note: &mut Option<String>,
) {
    pref_section(ui, theme, strong, "Global shortcut", true);
    pref_row(ui, theme, "Show Rostod", |ui| {
        let label = if *recording {
            "Press keys…".to_string()
        } else {
            pretty_hotkey(hotkey.as_str())
        };
        let field = ui.add(
            egui::Button::new(
                RichText::new(label)
                    .size(12.0)
                    .color(if *recording { theme.accent } else { theme.text }),
            )
            .fill(if *recording {
                theme.selection_fill()
            } else {
                Color32::TRANSPARENT
            })
            .stroke(Stroke::new(
                1.0_f32,
                if *recording {
                    theme.accent
                } else {
                    theme.border
                },
            ))
            .rounding(Rounding::same(6.0))
            .min_size(Vec2::new(150.0, 22.0)),
        );
        if field.clicked() {
            *recording = !*recording;
            *note = None;
        }

        if *recording {
            // Read the raw events: nothing in the panel should own this press.
            let pressed = ui.input(|i| {
                i.events.iter().find_map(|event| match event {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } => Some((*key, *modifiers)),
                    _ => None,
                })
            });
            if let Some((key, modifiers)) = pressed {
                if key == egui::Key::Escape {
                    *recording = false;
                } else if let Some(text) = hotkey_text(&modifiers, key) {
                    *hotkey = text;
                    *recording = false;
                    *note = None;
                } else {
                    *note = Some(
                        "Hold Ctrl or Alt, then a letter, number, F-key, Space, Enter or Tab."
                            .to_string(),
                    );
                }
            }
        }
    });
    ui.add_space(4.0);
    let message = match (note.as_ref(), *recording, registered) {
        (Some(text), _, _) => text.clone(),
        (None, true, _) => "Press the keys now; Esc cancels.".to_string(),
        (None, false, true) => "Click the shortcut, then press the keys you want.".to_string(),
        (None, false, false) => "That shortcut is already taken by another app.".to_string(),
    };
    ui.label(RichText::new(message).size(10.5).color(theme.dim));

    pref_section(ui, theme, strong, "In the panel", false);
    for (keys, action) in [
        ("Enter", "Open the selected item"),
        ("Esc", "Close the panel"),
        ("↑ ↓", "Move through the list"),
        ("← →", "Previous or next page"),
        ("Ctrl + P", "Pin or unpin the selection"),
    ] {
        pref_row(ui, theme, action, |ui| {
            ui.label(RichText::new(keys).size(12.0).color(theme.dim));
        });
    }
}

/// A round colour chip; the current accent gets a ring.
fn accent_swatch(
    ui: &mut egui::Ui,
    theme: &Theme,
    colour: Color32,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let centre = rect.center();
    ui.painter().circle_filled(centre, 8.0, colour);
    if selected {
        ui.painter()
            .circle_stroke(centre, 10.0, Stroke::new(2.0_f32, theme.text));
    } else if response.hovered() {
        ui.painter()
            .circle_stroke(centre, 10.0, Stroke::new(1.0_f32, theme.dim));
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// A small painted X; Segoe UI has no glyph egui can rely on for one.
fn close_button(ui: &mut egui::Ui, theme: &Theme) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, Rounding::same(4.0), theme.hover);
    }

    let center = rect.center();
    let d = 4.0;
    let stroke = Stroke::new(
        1.2_f32,
        if response.hovered() { theme.text } else { theme.dim },
    );
    ui.painter().line_segment(
        [
            egui::pos2(center.x - d, center.y - d),
            egui::pos2(center.x + d, center.y + d),
        ],
        stroke,
    );
    ui.painter().line_segment(
        [
            egui::pos2(center.x + d, center.y - d),
            egui::pos2(center.x - d, center.y + d),
        ],
        stroke,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// One entry in the Preferences category list.
fn nav_item(ui: &mut egui::Ui, theme: &Theme, label: &str, active: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(98.0, 24.0), Sense::click());
    let rounding = Rounding::same(6.0);

    if active {
        ui.painter().rect_filled(rect, rounding, theme.selection_fill());
    } else if response.hovered() {
        ui.painter().rect_filled(rect, rounding, theme.hover);
    }

    ui.painter().text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        if active { theme.text } else { theme.dim },
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// A titled group in the Preferences panel, with a hairline above it.
fn pref_section(
    ui: &mut egui::Ui,
    theme: &Theme,
    strong: &FontFamily,
    title: &str,
    first: bool,
) {
    if !first {
        ui.add_space(12.0);
        let rect = ui.max_rect();
        ui.painter().hline(
            egui::Rangef::new(rect.left(), rect.right()),
            ui.cursor().top(),
            Stroke::new(1.0_f32, theme.border),
        );
        ui.add_space(10.0);
    }
    ui.label(
        RichText::new(title)
            .font(FontId::new(11.0, strong.clone()))
            .color(theme.dim),
    );
    ui.add_space(6.0);
}

/// A settings row: label on the left, control right-aligned.
fn pref_row(ui: &mut egui::Ui, theme: &Theme, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(theme.text));
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}

/// A small gear, drawn rather than relying on a glyph being present.
fn gear_button(ui: &mut egui::Ui, theme: &Theme, open: bool, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size + 6.0), Sense::click());
    let center = rect.center();
    let color = if open || response.hovered() {
        theme.accent_fg()
    } else {
        theme.dim
    };
    let stroke = Stroke::new(1.3_f32, color);
    let painter = ui.painter();
    let radius = size * 0.28;
    let tooth = size * 0.10;

    for index in 0..8 {
        let angle = std::f32::consts::TAU * index as f32 / 8.0;
        let (sin, cos) = angle.sin_cos();
        painter.line_segment(
            [
                egui::pos2(center.x + cos * radius, center.y + sin * radius),
                egui::pos2(
                    center.x + cos * (radius + tooth),
                    center.y + sin * (radius + tooth),
                ),
            ],
            stroke,
        );
    }
    painter.circle_stroke(center, radius, stroke);
    painter.circle_filled(center, radius * 0.42, theme.panel);
    painter.circle_stroke(center, radius * 0.42, stroke);

    response
}

/// The middle of a tile: dropping there groups pins, the edges reorder them.
fn middle(rect: Rect) -> Rect {
    rect.shrink2(Vec2::new(rect.width() * 0.3, rect.height() * 0.28))
}

fn shorten(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
