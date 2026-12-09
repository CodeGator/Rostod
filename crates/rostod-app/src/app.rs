//! The launcher window: search, pinned apps, app views, keyboard navigation,
//! footer.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, FontFamily, FontId, Id, Layout, Margin, Rect, RichText, Rounding,
    Sense, Stroke, Vec2,
};
use global_hotkey::hotkey::HotKey;

use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::about::{about_window, AboutState};
use crate::menu::{app_menu, AppCommand};
use crate::prefs::{
    close_button, gear_button, keys_page, nav_item, pref_row, pref_section, startup_page,
    themes_page, PrefPage,
};
use crate::tabs::TabView;
use rostod_core::apps::{self, AppEntry};
use rostod_core::plan::{
    DropTarget, Header, Item, PinCell, Plan, Row, CARD_H, GAP, INDENT, LIST_H, PIN_COLS, PIN_GAP,
    PIN_GUTTER, PIN_H, PIN_ROWS,
};
use rostod_core::settings::{
    self, Anchor, Handle, MonitorChoice, Pin, Settings, TabSize, ViewMode,
};
use rostod_windows::context;
use rostod_windows::hotkey::{hotkey_from_text, pretty_hotkey, register_hotkey};
use rostod_windows::icons;
use rostod_windows::monitors;
use rostod_windows::single;
use rostod_windows::startup;
use rostod_windows::sync;
use rostod_windows::taskbar;
use rostod_windows::theme::Theme;
use rostod_windows::tray;

/// The panel is resizable, between a size the layout still reads at and one
/// that stops being a launcher and starts being a window.
pub const MIN_W: f32 = 520.0;
pub const MIN_H: f32 = 400.0;
pub const MAX_W: f32 = 1200.0;
pub const MAX_H: f32 = 1000.0;

/// Room around the handle's nub inside its own window, so the pointer can find
/// it before it has slid out.
const HANDLE_PAD: f32 = 3.0;

/// The handle keeps a window of its own; this is the name it is known by.
const HANDLE_WINDOW: &str = "rostod_handle";

/// The panel's opening size: the one it was last left at, kept inside its
/// limits. A monitor too small to show it clamps it again when it is placed.
pub fn initial_size(settings: &Settings) -> (f32, f32) {
    (
        settings.width.clamp(MIN_W, MAX_W),
        settings.height.clamp(MIN_H, MAX_H),
    )
}

/// A size the panel can open at on this monitor: within its limits, and no
/// larger than the work area, measured in the logical points it is laid out in.
fn fit_size(size: (f32, f32), monitor: &monitors::Monitor) -> (f32, f32) {
    let scale = if monitor.scale > 0.1 {
        monitor.scale
    } else {
        1.0
    };
    let room_w = monitor.work.w as f32 / scale;
    let room_h = monitor.work.h as f32 / scale;
    (
        size.0.clamp(MIN_W, MAX_W.min(room_w).max(MIN_W)),
        size.1.clamp(MIN_H, MAX_H.min(room_h).max(MIN_H)),
    )
}

/// Room the All section keeps when the Pinned block is expanded, so pins can
/// take the rest of the window without hiding the list altogether.
const ALL_FLOOR_H: f32 = 120.0;

type IconMessage = (String, egui::TextureHandle);

/// A finished rescan: Start Menu shortcuts, and the Store app list when the
/// rescan asked the shell for one.
type Rescan = (Vec<AppEntry>, Option<Vec<AppEntry>>);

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
    /// Why the last click opened nothing, said in the panel.
    launch_note: Option<String>,
    show_requested: Arc<AtomicBool>,
    hide_requested: Arc<AtomicBool>,
    _hotkey_manager: Option<GlobalHotKeyManager>,
    hotkey_ok: bool,
    ever_focused: bool,
    positioned: bool,
    letter_panel: bool,
    scroll_to_letter: Option<char>,
    /// Where the All list sits this frame, and which letters have apps: the
    /// letter grid covers the one and greys out the rest.
    list_rect: Rect,
    letters_present: HashSet<char>,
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
    /// The About window, opened from the footer.
    about_open: bool,
    about: AboutState,
    /// The registered global summon shortcut, if one took.
    hotkey: Option<HotKey>,
    /// Whether the Key bindings page is waiting for a key press.
    recording_hotkey: bool,
    /// Why the last press could not be used as a shortcut.
    hotkey_note: Option<String>,
    /// Whether the sign-in entry starts this copy of Rostod.
    start_at_login: bool,
    startup_note: Option<String>,
    /// A taskbar pin request waiting for the Windows prompt.
    pin_request: Option<windows_future::IAsyncOperation<bool>>,
    /// What to say under the taskbar pin button.
    pin_note: Option<String>,
    /// Launched at sign-in: hide the panel once the event loop is running.
    start_hidden: bool,
    folders_expanded: HashSet<String>,
    /// Why the saved settings could not be read, if they could not: said in
    /// Preferences, so an empty panel comes with its reason.
    settings_note: Option<String>,
    settings: Settings,
    /// Which tab is open, and the strip's editor, picker and drag.
    tabs: TabView,
    store_rx: Option<Receiver<Vec<AppEntry>>>,
    /// Store apps, kept so a shortcut rescan can be merged with them.
    uwp: Vec<AppEntry>,
    /// A shortcut or Store-app rescan running in the background, if one is.
    /// The Store list rides along only when the user asked for a full rescan;
    /// otherwise it is `None` and the last one is reused.
    rescan_rx: Option<Receiver<Rescan>>,
    /// Fingerprint of the Start Menu trees when they were last read.
    roots_fingerprint: u64,
    last_watch: Instant,
    /// Registry uninstallers, scanned once in the background at startup.
    uninstall_rx: Option<Receiver<context::Uninstallers>>,
    uninstallers: context::Uninstallers,
    /// Keys of apps that offer Uninstall, so tiles never rescan the registry
    /// every frame.
    uninstallable_keys: HashSet<String>,
    icons: HashMap<String, egui::TextureHandle>,
    egui_ctx: egui::Context,
    icon_tx: Sender<IconMessage>,
    icon_rx: Receiver<IconMessage>,
    sync_tx: Sender<Result<Vec<sync::PinEntry>, String>>,
    sync_rx: Receiver<Result<Vec<sync::PinEntry>, String>>,
    /// A Start layout waiting for the packaged-app list so its UWP pins match.
    pending_sync: Option<Vec<sync::PinEntry>>,
    /// An import is in flight, so the empty Pinned block can say so.
    importing: bool,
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
    /// Whether the panel is off screen, leaving only its handle.
    hidden: bool,
    /// What the handle's own window draws, shared with that window's frame.
    handle_view: Arc<Mutex<HandleView>>,
    /// Tray icon, created on the first update once the event loop is pumping.
    _tray: Option<tray::Tray>,
    tray_tried: bool,
}

/// What the handle window draws. The panel is off screen while it is up, so its
/// frame owns the slide animation and the panel only leaves it the geometry.
struct HandleView {
    theme: Theme,
    mode: Handle,
    anchor: Anchor,
    /// The nub at full size, in the handle window's own points.
    nub: Rect,
    /// How far it has slid out: 0 tucked in, 1 fully out.
    out: f32,
    /// Clicking the handle asks for the panel the same way the hotkey does.
    show: Arc<AtomicBool>,
    /// The panel's context, woken when the handle is clicked.
    panel: egui::Context,
}

impl RostodApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        apps: Vec<AppEntry>,
        settings: Settings,
        settings_note: Option<String>,
        show_requested: Arc<AtomicBool>,
        start_hidden: bool,
    ) -> Self {
        Theme::install_fonts(&cc.egui_ctx);
        let theme = Theme::load();
        theme.apply(&cc.egui_ctx);

        // Windows will not pin an app it cannot find in Start, so keep a
        // per-user entry pointing at this copy before the pin is requested.
        let pin_note = taskbar::ensure_start_entry().err();

        // The settings come in from `main`, which also sized the window from
        // them, so the saved summon shortcut is registered below.
        //
        // Nothing is seeded into the pins: a pin names a shortcut that exists on
        // this machine only, so any invented list would be wrong on the next
        // one. A fresh profile opens with an empty Pinned block and fills it by
        // pinning, or all at once from the preferences with "Sync from Start".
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
        // An app the user removed from Rostod stays removed across restarts.
        let apps: Vec<AppEntry> = apps
            .into_iter()
            .filter(|app| !settings.is_hidden(&app.key))
            .collect();
        icons::spawn_loader(cc.egui_ctx.clone(), apps.clone(), icon_tx.clone());
        let hide_requested = Arc::new(AtomicBool::new(false));
        let handle_view = Arc::new(Mutex::new(HandleView {
            theme,
            mode: settings.handle,
            anchor: settings.anchor,
            nub: Rect::NOTHING,
            out: 0.0,
            show: show_requested.clone(),
            panel: cc.egui_ctx.clone(),
        }));
        single::watch_activation_requests(
            show_requested.clone(),
            hide_requested.clone(),
            cc.egui_ctx.clone(),
        );

        Self {
            apps,
            query: String::new(),
            selected: 0,
            scroll_to_selected: false,
            focus_search: true,
            search_focused: true,
            pending_launch: None,
            launch_note: None,
            show_requested,
            hide_requested,
            _hotkey_manager: manager,
            hotkey_ok,
            ever_focused: false,
            positioned: false,
            letter_panel: false,
            scroll_to_letter: None,
            list_rect: Rect::NOTHING,
            letters_present: HashSet::new(),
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
            about_open: false,
            about: AboutState::default(),
            hotkey,
            recording_hotkey: false,
            hotkey_note: None,
            start_at_login: startup::current(),
            startup_note: None,
            pin_request: None,
            pin_note,
            start_hidden,
            folders_expanded: HashSet::new(),
            settings_note,
            settings,
            tabs: TabView::default(),
            store_rx: Some(apps::spawn_uwp_lookup()),
            uwp: Vec::new(),
            rescan_rx: None,
            roots_fingerprint: apps::shortcut_roots_fingerprint(),
            last_watch: Instant::now(),
            uninstall_rx: Some(context::spawn_uninstall_scan()),
            uninstallers: context::Uninstallers::new(),
            uninstallable_keys: HashSet::new(),
            icons: HashMap::new(),
            egui_ctx: cc.egui_ctx.clone(),
            icon_tx,
            icon_rx,
            sync_tx,
            sync_rx,
            pending_sync: None,
            importing: false,
            sync_status: None,
            theme,
            last_theme_check: Instant::now(),
            show_grace: Instant::now(),
            monitors: monitors::list(),
            reposition_at: None,
            // A sign-in launch hides the panel in the first update, which is
            // when its handle takes over.
            hidden: false,
            handle_view,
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
            .filter_map(|(index, app)| {
                apps::fuzzy_score(&app.name_lower, query).map(|s| (s, index))
            })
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
            AppCommand::AddToTab(tab) => {
                let key = self.apps[index].key.clone();
                if self.settings.tab_add_app(tab, &key) {
                    settings::save(&self.settings);
                }
            }
            AppCommand::RemoveFromTab => {
                let key = self.apps[index].key.clone();
                if let Some(tab) = self.tabs.active {
                    self.settings.tab_remove_app(tab, &key);
                    settings::save(&self.settings);
                }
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
            AppCommand::RemoveFromStart => {
                let app = self.apps[index].clone();
                if self.settings.hide_app(&app.key, &app.name) {
                    settings::save(&self.settings);
                }
                self.apps.retain(|other| other.key != app.key);
                self.icons.remove(&app.key);
                self.selected = self.selected.min(self.apps.len().saturating_sub(1));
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
        self.hidden = true;
        self.query.clear();
        self.launch_note = None;
        self.selected = 0;
        self.letter_panel = false;
        self.drag_pin = None;
        self.drop_target = None;
        self.open_folder = None;
        self.view_menu_open = false;
        self.preferences_open = false;
        self.about_open = false;
        self.tabs.clear();
        self.ever_focused = false;
        // The panel's window is not repainted while it is hidden, so the handle
        // has to be put up here rather than waiting for the next frame.
        self.sync_handle(ctx);
    }

    fn pump_hotkey(&mut self, ctx: &egui::Context) {
        if self.hide_requested.swap(false, Ordering::Relaxed) {
            self.hide(ctx);
            return;
        }
        if self.show_requested.swap(false, Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            self.hidden = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.query.clear();
            self.launch_note = None;
            self.selected = 0;
            self.letter_panel = false;
            self.drag_pin = None;
            self.drop_target = None;
            self.open_folder = None;
            self.view_menu_open = false;
            self.preferences_open = false;
            self.about_open = false;
            self.tabs.picker = None;
            self.tabs.editor = None;
            self.tabs.drag = None;
            self.tabs.drag_hover = None;
            self.tabs.moving_app = None;
            self.focus_search = true;
            self.show_grace = Instant::now() + Duration::from_millis(600);
            // Look for newly installed apps straight away, not after a tick.
            self.last_watch = Instant::now() - Duration::from_secs(5);
            self.refresh_theme(ctx, true);
            self.place(ctx);
            self.reposition_at = Some(Instant::now() + Duration::from_millis(300));
        }
    }

    /// Ask Windows to pin the app; its prompt is polled by pump_pin_request.
    fn request_pin(&mut self) {
        self.pin_note = None;
        match taskbar::request_pin() {
            Ok(request) => {
                self.pin_request = Some(request);
                self.pin_note = Some("Approve the Windows prompt to add the icon.".to_string());
            }
            Err(err) => self.pin_note = Some(err),
        }
    }

    fn pump_pin_request(&mut self, ctx: &egui::Context) {
        let Some(request) = self.pin_request.take() else {
            return;
        };
        match request.Status() {
            Ok(windows_future::AsyncStatus::Completed) => {
                self.pin_note = Some(match request.GetResults() {
                    Ok(true) => "Rostod is pinned to the taskbar.".to_string(),
                    Ok(false) => "Windows did not add the taskbar icon.".to_string(),
                    Err(err) => format!("Could not read the pin result: {err}"),
                });
                self.show_grace = Instant::now() + Duration::from_millis(800);
            }
            Ok(windows_future::AsyncStatus::Started) => {
                self.pin_request = Some(request);
                ctx.request_repaint_after(Duration::from_millis(120));
            }
            Ok(_) => {
                self.pin_note = Some("Windows cancelled the pin request.".to_string());
                self.show_grace = Instant::now() + Duration::from_millis(800);
            }
            Err(err) => {
                self.pin_note = Some(format!("Could not check the pin request: {err}"));
            }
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
            self.prune_hidden();
            // The list is complete now, so cached icons nothing names are waste.
            icons::prune(&self.apps);
            self.refresh_uninstallable();

            // A profile that has never had pins takes this machine's Start pins,
            // once: the marker keeps an emptied list meaning "I emptied it".
            // Packaged pins can only match now, so the import waits for this.
            if self.settings.pins.is_empty() && !self.settings.pins_imported {
                let ctx = self.egui_ctx.clone();
                self.start_sync(&ctx);
            }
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
            let _ = tx.send((apps::build_index(), None));
        });
        self.rescan_rx = Some(rx);
    }

    /// Re-read this machine's app list — Start Menu shortcuts and Store apps
    /// both — and, when asked, redraw every icon from the shell.
    fn rescan_now(&mut self, redraw_icons: bool) {
        if self.rescan_rx.is_some() {
            return;
        }
        if redraw_icons {
            icons::clear();
            self.icons.clear();
        }
        self.roots_fingerprint = apps::shortcut_roots_fingerprint();
        self.last_watch = Instant::now();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send((apps::build_index(), Some(apps::store_apps())));
        });
        self.rescan_rx = Some(rx);
    }

    /// Leave out the apps the user took out of Rostod.
    fn prune_hidden(&mut self) {
        if self.settings.hidden.is_empty() {
            return;
        }
        let hidden = &self.settings.hidden;
        self.apps
            .retain(|app| !hidden.iter().any(|gone| gone.key == app.key));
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
        let Some((shortcuts, store)) = received else {
            return;
        };
        self.rescan_rx = None;
        // A full rescan brings its own Store list; a Start Menu change reuses
        // the one read at launch.
        if let Some(store) = store {
            self.uwp = store;
        }
        let fresh = apps::merge(shortcuts, self.uwp.clone());
        // Only the icons that arrived with the new apps need loading.
        let missing: Vec<AppEntry> = fresh
            .iter()
            .filter(|app| !self.icons.contains_key(&app.key))
            .cloned()
            .collect();
        icons::spawn_loader(self.egui_ctx.clone(), missing, self.icon_tx.clone());
        self.apps = fresh;
        self.prune_hidden();
        // Only a complete list may sweep; store apps have no shortcuts.
        if self.store_rx.is_none() {
            icons::prune(&self.apps);
        }
        self.refresh_uninstallable();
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
            self.refresh_uninstallable();
        }
    }

    /// Which apps offer Uninstall; recomputed only when the inputs change.
    fn refresh_uninstallable(&mut self) {
        self.uninstallable_keys = self
            .apps
            .iter()
            .filter(|app| context::uninstallable(app, &self.uninstallers))
            .map(|app| app.key.clone())
            .collect();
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
        let size = fit_size((self.settings.width, self.settings.height), &monitor);
        // A size saved on another monitor, or dragged past this one's edges,
        // is brought back in before the anchor is worked out from it.
        let now = ctx.screen_rect().size();
        if (now.x - size.0).abs() > 0.5 || (now.y - size.1).abs() > 0.5 {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(size.0, size.1)));
        }
        let (x, y) = monitors::anchor_pos(&monitor.work, monitor.scale, size, self.settings.anchor);
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
        self.positioned = true;
    }

    /// Keep the handle on the panel's docked edge, and on screen only while the
    /// panel itself is not: it is the mouse's way back in.
    fn sync_handle(&mut self, ctx: &egui::Context) {
        let place = monitors::resolve(&self.monitors, &self.settings.monitor).and_then(|monitor| {
            let size = fit_size((self.settings.width, self.settings.height), &monitor);
            monitors::handle_place(&monitor.work, monitor.scale, size, self.settings.anchor)
        });
        let shown = place.is_some() && self.settings.handle != Handle::Off && self.hidden;

        let mut builder = egui::ViewportBuilder::default()
            .with_title("Rostod handle")
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_taskbar(false)
            .with_always_on_top()
            // It is a doorbell, not a window: it must never take the keyboard.
            .with_active(false)
            .with_visible(shown);

        if let Some(place) = place {
            let pad = HANDLE_PAD;
            builder = builder
                .with_inner_size(Vec2::new(place.w + pad * 2.0, place.h + pad * 2.0))
                .with_position(egui::pos2(place.x - pad, place.y - pad));
            if let Ok(mut view) = self.handle_view.lock() {
                view.theme = self.theme;
                view.mode = self.settings.handle;
                view.anchor = self.settings.anchor;
                view.nub = Rect::from_min_size(egui::pos2(pad, pad), Vec2::new(place.w, place.h));
            }
        }

        let id = egui::ViewportId::from_hash_of(HANDLE_WINDOW);
        let view = self.handle_view.clone();
        ctx.show_viewport_deferred(id, builder, move |ctx, class| {
            draw_handle(ctx, class, &view)
        });
        // The builder's `visible` only counts as an existing window is made, so
        // a handle that is already up has to be hidden and shown by command.
        ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Visible(shown));
    }

    /// Remember a size the user dragged out, once the drag has settled.
    fn track_size(&mut self, ctx: &egui::Context) {
        // Mid-drag the size changes every frame; write it once, when it stops.
        if ctx.input(|input| input.pointer.any_down()) {
            return;
        }
        let size = ctx.screen_rect().size();
        let (width, height) = (size.x.clamp(MIN_W, MAX_W), size.y.clamp(MIN_H, MAX_H));
        if (width - self.settings.width).abs() > 0.5 || (height - self.settings.height).abs() > 0.5
        {
            self.settings.width = width;
            self.settings.height = height;
            settings::save(&self.settings);
        }
    }

    fn handle_focus(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if focused {
            self.ever_focused = true;
        } else if self.ever_focused
            && self.pin_request.is_none()
            && Instant::now() >= self.show_grace
        {
            self.hide(ctx);
        }
    }

    /// Windows changes theme and accent live; poll the registry and restyle.
    fn refresh_theme(&mut self, ctx: &egui::Context, force: bool) {
        if !force && self.last_theme_check.elapsed() < Duration::from_millis(750) {
            return;
        }
        self.last_theme_check = Instant::now();
        let fresh =
            Theme::load().with_overrides(self.settings.theme.dark(), self.accent_override());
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
        // A tab name being typed owns the keyboard; Escape cancels it there.
        if self.tabs.editor.is_some() {
            return;
        }
        // The Add apps list swallows Escape rather than closing the panel.
        if self.tabs.picker.is_some() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.tabs.picker = None;
            }
            return;
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Tab)) {
            let step = if ctx.input(|i| i.modifiers.shift) {
                -1
            } else {
                1
            };
            self.cycle_tab(step);
        }
        let count = plan.len();

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.view_menu_open {
                self.view_menu_open = false;
            } else if self.preferences_open {
                self.preferences_open = false;
            } else if self.about_open {
                self.about_open = false;
            } else if self.open_folder.is_some() {
                self.open_folder = None;
            } else if self.letter_panel {
                self.letter_panel = false;
            } else {
                self.hide(ctx);
            }
        }

        // A tab has no list or grid to move through.
        if self.tabs.active.is_some() {
            return;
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
                Some(Item::App(index)) => self.pending_launch = Some(self.apps[*index].key.clone()),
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

                // The tab strip: Start, then the user's tabs, then `+`.
                self.draw_tab_strip(ui, &theme);
                ui.add_space(10.0);

                if let Some(index) = self.tabs.active {
                    self.draw_tab_page(ui, index, footer_h, &theme);
                } else {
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
                        &mut actions,
                    );
                    if plan.pinned_rows > 0 {
                        ui.add_space(PIN_GUTTER);
                    } else if self.importing {
                        // The block is empty until the import lands; say why.
                        ui.label(
                            RichText::new("Importing your pins from the Start menu…")
                                .size(11.0)
                                .color(theme.dim),
                        );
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
                    self.list_rect = Rect::from_min_size(
                        ui.cursor().min,
                        Vec2::new(ui.available_width(), scroll_height),
                    );
                    self.letters_present = plan
                        .rows
                        .iter()
                        .filter_map(|row| match &row.header {
                            Some(Header::Letter(text)) => text.chars().next(),
                            _ => None,
                        })
                        .collect();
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
                                                .font(FontId::new(13.5, strong.clone()))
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
                                let vertical = row.vertical;
                                // Start's list separates its rows with a hairline.
                                let divider = !vertical && row.cols == 1;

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
                                                let response = if vertical {
                                                    grid_tile(
                                                        ui,
                                                        &theme,
                                                        app,
                                                        icons[index].as_ref(),
                                                        width,
                                                        height,
                                                        selected,
                                                    )
                                                } else {
                                                    app_tile(
                                                        ui,
                                                        &theme,
                                                        app,
                                                        icons[index].as_ref(),
                                                        width,
                                                        height,
                                                        RowVisual { selected, divider },
                                                    )
                                                };

                                                if response.hovered() {
                                                    self.selected = position;
                                                    self.scroll_to_selected = false;
                                                }
                                                if response.clicked() {
                                                    actions.launch = Some(index);
                                                }
                                                if response.drag_started() {
                                                    self.tabs.drag = Some(app.key.clone());
                                                }
                                                // The tile being carried fades out.
                                                if self.tabs.drag.as_deref()
                                                    == Some(app.key.as_str())
                                                {
                                                    ui.painter().rect_filled(
                                                        response.rect,
                                                        Rounding::same(6.0),
                                                        theme.panel.gamma_multiply(0.6),
                                                    );
                                                }
                                                if selected && self.scroll_to_selected && !scrolled
                                                {
                                                    response.scroll_to_me(Some(Align::Center));
                                                    scrolled = true;
                                                }

                                                let is_pinned = self.settings.is_pinned(&app.key);
                                                let can_remove =
                                                    self.uninstallable_keys.contains(&app.key);
                                                response.context_menu(|ui| {
                                                    if let Some(command) = app_menu(
                                                        ui,
                                                        app,
                                                        is_pinned,
                                                        false,
                                                        can_remove,
                                                        &self.settings.tabs,
                                                        false,
                                                    ) {
                                                        actions.command = Some((index, command));
                                                    }
                                                });
                                            }
                                            Item::Folder { name, expanded, .. } => {
                                                let response = folder_tile(
                                                    ui, &theme, name, *expanded, width, selected,
                                                );
                                                if response.hovered() {
                                                    self.selected = position;
                                                    self.scroll_to_selected = false;
                                                }
                                                if response.clicked() {
                                                    actions.folder = Some(name.clone());
                                                }
                                                if selected && self.scroll_to_selected && !scrolled
                                                {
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
                                                if selected && self.scroll_to_selected && !scrolled
                                                {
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
                            if plan.is_empty() {
                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new("No apps match that search").color(theme.dim),
                                );
                            }
                        });
                }

                ui.horizontal(|ui| {
                    ui.label(RichText::new("Rostod").size(11.0).color(theme.dim));
                    if self.tabs.drag.is_some() {
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new("release on a tab to add this app")
                                .size(11.0)
                                .color(theme.dim),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let gear = gear_button(ui, &theme, self.preferences_open, 16.0);
                        if gear.clicked() {
                            self.preferences_open = !self.preferences_open;
                            self.preferences_opened = Instant::now();
                            if self.preferences_open {
                                self.start_at_login = startup::current();
                            }
                        }
                        let about = ui.add(
                            egui::Button::new(RichText::new("About").size(11.0).color(theme.dim))
                                .frame(false),
                        );
                        if about.clicked() {
                            self.about_open = true;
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
        self.draw_tab_picker(ctx);
        self.draw_drag_ghost(ctx);

        self.draw_letter_panel(ctx);
        self.draw_folder_overlay(ctx);
        self.draw_preferences(ctx);
        self.draw_about(ctx);
        self.draw_launch_note(ctx);
    }

    /// A launch Windows refused, shown at the foot of the panel while it stays
    /// open. Silence was the complaint: a click that opens nothing now says so.
    fn draw_launch_note(&mut self, ctx: &egui::Context) {
        let Some(note) = self.launch_note.clone() else {
            return;
        };
        let theme = self.theme;
        let screen = ctx.screen_rect();

        egui::Area::new(Id::new("rostod_launch_note"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(screen.center().x, screen.bottom() - 52.0))
            .pivot(Align2::CENTER_BOTTOM)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme.popup)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .show(ui, |ui| {
                        ui.set_max_width(500.0);
                        ui.label(RichText::new(note).size(11.5).color(theme.text));
                    });
            });
    }

    /// About Rostod, opened from the footer.
    fn draw_about(&mut self, ctx: &egui::Context) {
        if !self.about_open {
            return;
        }
        self.about_open = about_window(ctx, &self.theme, &mut self.about);
    }

    /// The strip above the panel: Start, the user's tabs, and `+`.
    fn draw_tab_strip(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let mut switch: Option<Option<usize>> = None;
        let mut rename: Option<(Option<usize>, String)> = None;
        let mut delete: Option<usize> = None;
        let mut drop_on: Option<usize> = None;
        let mut hover_tab: Option<usize> = None;
        let mut create = false;
        let dragging = self.tabs.drag.is_some();
        let released = ui.input(|input| input.pointer.any_released());
        let mut moving = self.tabs.moving;
        let mut move_to: Option<usize> = None;

        ui.horizontal(|ui| {
            if tab_pill(ui, theme, "Start", self.tabs.active.is_none(), false).clicked() {
                switch = Some(None);
            }
            // The tabs scroll sideways so `+` never leaves the panel.
            let room = (ui.available_width() - 30.0).max(80.0);
            egui::ScrollArea::horizontal()
                .id_salt("rostod_tab_strip")
                .max_width(room)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                // Dragging a pill rearranges tabs; it must not scroll the strip.
                .drag_to_scroll(false)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (index, tab) in self.settings.tabs.iter().enumerate() {
                            let active = self.tabs.active == Some(index);
                            let label = shorten(&tab.name, 18);
                            let response = tab_pill(ui, theme, &label, active, dragging);
                            if dragging && response.contains_pointer() {
                                hover_tab = Some(index);
                                if released {
                                    drop_on = Some(index);
                                }
                                continue;
                            }
                            // Press and drag one pill over another to move it.
                            if moving.is_none() && response.drag_started() {
                                moving = Some(index);
                            }
                            if moving == Some(index) {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                ui.painter().rect_stroke(
                                    response.rect,
                                    Rounding::same(11.0),
                                    Stroke::new(1.5_f32, theme.accent),
                                );
                            } else if moving.is_some() && response.contains_pointer() {
                                // Show the slot the tab would take.
                                ui.painter().rect_stroke(
                                    response.rect,
                                    Rounding::same(11.0),
                                    Stroke::new(1.0_f32, theme.accent.gamma_multiply(0.55)),
                                );
                                if released {
                                    move_to = Some(index);
                                }
                            }
                            if response.clicked() {
                                switch = Some(Some(index));
                            }
                            let name = tab.name.clone();
                            response.context_menu(|ui| {
                                if ui.button("Rename").clicked() {
                                    rename = Some((Some(index), name.clone()));
                                    ui.close_menu();
                                }
                                if ui.button("Delete").clicked() {
                                    delete = Some(index);
                                    ui.close_menu();
                                }
                            });
                        }
                    });
                });
            if tab_pill(ui, theme, "+", false, false).clicked() {
                create = true;
            }
        });

        self.tabs.drag_hover = if dragging { hover_tab } else { None };

        if let Some(index) = drop_on {
            if let Some(key) = self.tabs.drag.clone() {
                self.tabs.add_app(&mut self.settings, index, &key);
                // Show where the app landed.
                switch = Some(Some(index));
            }
        } else if released || !ui.input(|input| input.pointer.any_down()) {
            // A release outside the window never reaches this frame, so also
            // give up whenever the mouse is no longer held down.
            self.tabs.drag = None;
        }

        if let (Some(from), Some(to)) = (moving, move_to) {
            self.tabs.move_tab(&mut self.settings, from, to);
        }
        self.tabs.moving = if released || !ui.input(|input| input.pointer.any_down()) {
            None
        } else {
            moving
        };

        if let Some((target, mut text)) = self.tabs.editor.take() {
            let mut commit = false;
            let mut cancel = false;
            ui.horizontal(|ui| {
                let field = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .desired_width(140.0)
                        .hint_text("Tab name"),
                );
                field.request_focus();
                if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    commit = true;
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
                if ui.button("Save").clicked() {
                    commit = true;
                }
            });
            if commit {
                self.apply_tab_edit(target, text);
            } else if cancel {
                self.tabs.editor = None;
            } else {
                self.tabs.editor = Some((target, text));
            }
        }
        if create {
            self.tabs.editor = Some((None, String::new()));
        }
        if let Some((target, name)) = rename {
            self.tabs.editor = Some((target, name));
        }
        if let Some(index) = delete {
            // Deleting the open tab returns to Start; the picker, which is
            // addressed by index, closes either way.
            self.tabs.delete(&mut self.settings, index);
        }
        if let Some(target) = switch {
            self.activate_tab(target);
        }
    }

    /// Create or rename a tab from the name being typed.
    fn apply_tab_edit(&mut self, target: Option<usize>, name: String) {
        if self.tabs.set_name(&mut self.settings, target, &name) {
            self.enter_tab_state();
        }
    }

    /// Show Start (`None`) or one of the tabs.
    fn activate_tab(&mut self, target: Option<usize>) {
        if target.is_some_and(|index| index >= self.settings.tabs.len()) {
            return;
        }
        self.tabs.activate(target, self.settings.tabs.len());
        self.enter_tab_state();
    }

    /// Start's search, flyouts and focus belong to Start, not to a tab.
    fn enter_tab_state(&mut self) {
        self.query.clear();
        self.search_focused = false;
        self.focus_search = self.tabs.active.is_none();
        self.open_folder = None;
        self.view_menu_open = false;
        self.letter_panel = false;
    }

    /// Ctrl+Tab through Start and the tabs, wrapping at either end.
    fn cycle_tab(&mut self, step: isize) {
        self.tabs.cycle(self.settings.tabs.len(), step);
        self.enter_tab_state();
    }

    /// A tab's own page: large tiles, no search, no pinned block.
    fn draw_tab_page(&mut self, ui: &mut egui::Ui, index: usize, footer_h: f32, theme: &Theme) {
        let Some(tab) = self.settings.tabs.get(index) else {
            self.tabs.active = None;
            return;
        };
        let title = tab.name.clone();
        let size = tab.size;
        let shape = TileShape::for_size(size);
        let keys = tab.apps.clone();
        // Uninstalled keys stay in the settings; only live apps are shown. Each
        // pair keeps the app's index and its place in the stored list, so a
        // drag can rewrite the order the settings hold.
        let members: Vec<(usize, usize)> = keys
            .iter()
            .enumerate()
            .filter_map(|(stored, key)| {
                self.apps
                    .iter()
                    .position(|app| &app.key == key)
                    .map(|index| (index, stored))
            })
            .collect();
        let strong = FontFamily::Name("strong".into());

        let mut open_picker: Option<egui::Pos2> = None;
        let mut new_size: Option<TabSize> = None;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(title)
                    .font(FontId::new(18.0, strong.clone()))
                    .color(theme.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let picker_open = matches!(self.tabs.picker, Some((open, _)) if open == index);
                let label = if picker_open { "Done" } else { "+ Add apps" };
                let add = ui.add(
                    egui::Button::new(RichText::new(label).size(12.0).color(theme.accent))
                        .frame(false),
                );
                if add.clicked() {
                    if picker_open {
                        self.tabs.picker = None;
                    } else {
                        open_picker = Some(add.rect.left_bottom());
                    }
                }
                ui.add_space(12.0);
                // Icon size for this tab alone, the three steps Start had.
                let mut picked = size;
                egui::ComboBox::from_id_salt(("tab_size", index))
                    .selected_text(format!("Icons: {}", size.label()))
                    .width(104.0)
                    .show_ui(ui, |ui| {
                        for choice in [TabSize::Small, TabSize::Medium, TabSize::Large] {
                            ui.selectable_value(&mut picked, choice, choice.label());
                        }
                    });
                if picked != size {
                    new_size = Some(picked);
                }
                ui.add_space(12.0);
                let count = members.len();
                ui.label(
                    RichText::new(if count == 1 {
                        "1 app".to_string()
                    } else {
                        format!("{count} apps")
                    })
                    .size(11.0)
                    .color(theme.dim),
                );
            });
        });
        if let Some(anchor) = open_picker {
            self.tabs.picker = Some((index, anchor));
            self.tabs.picker_query.clear();
            self.tabs.picker_opened = Instant::now();
        }
        if let Some(size) = new_size {
            self.tabs.set_tab_size(&mut self.settings, index, size);
        }
        ui.add_space(10.0);

        let mut launch: Option<usize> = None;
        let mut command: Option<(usize, AppCommand)> = None;
        let mut move_from: Option<usize> = None;
        let mut move_to: Option<usize> = None;
        let moving = self.tabs.moving_app;
        let released = ui.input(|input| input.pointer.any_released());
        let scroll_height = (ui.available_height() - footer_h).max(80.0);

        egui::ScrollArea::vertical()
            .id_salt("rostod_tab_page")
            .max_height(scroll_height)
            .auto_shrink([false, false])
            // Carrying a tile reorders it; it must not pan the page.
            .drag_to_scroll(false)
            .show(ui, |ui| {
                if members.is_empty() {
                    ui.add_space(28.0);
                    ui.label(
                        RichText::new(
                            "No apps yet. Use + Add apps above, or drag an app from Start onto this tab.",
                        )
                        .size(12.0)
                        .color(theme.dim),
                    );
                    return;
                }
                ui.spacing_mut().item_spacing = Vec2::new(GAP, GAP);
                let cols = shape.columns;
                let content_width = ui.available_width();
                let width = ((content_width - GAP * (cols as f32 - 1.0)) / cols as f32 - 1.0)
                    .max(60.0);
                for chunk in members.chunks(cols) {
                    ui.horizontal(|ui| {
                        for &(app_index, stored) in chunk {
                            let app = &self.apps[app_index];
                            let icon = self.icons.get(&app.key).cloned();
                            let response =
                                tab_tile(ui, theme, app, icon.as_ref(), width, &shape);
                            if moving.is_none() && response.drag_started() {
                                move_from = Some(stored);
                            }
                            let carried = moving == Some((index, stored))
                                || move_from == Some(stored);
                            if carried {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                ui.painter().rect_stroke(
                                    response.rect,
                                    Rounding::same(8.0),
                                    Stroke::new(1.5_f32, theme.accent),
                                );
                            } else if moving.is_some() && response.contains_pointer() {
                                // Outline the place the tile would take.
                                ui.painter().rect_stroke(
                                    response.rect,
                                    Rounding::same(8.0),
                                    Stroke::new(1.0_f32, theme.accent.gamma_multiply(0.55)),
                                );
                                if released {
                                    move_to = Some(stored);
                                }
                            }
                            if response.clicked() {
                                launch = Some(app_index);
                            }
                            let pinned = self.settings.is_pinned(&app.key);
                            let can_remove = self.uninstallable_keys.contains(&app.key);
                            response.context_menu(|ui| {
                                if let Some(choice) = app_menu(
                                    ui,
                                    app,
                                    pinned,
                                    false,
                                    can_remove,
                                    &self.settings.tabs,
                                    true,
                                ) {
                                    command = Some((app_index, choice));
                                }
                            });
                        }
                    });
                }
            });

        if let Some(stored) = move_from {
            self.tabs.moving_app = Some((index, stored));
        }
        if let (Some((from_tab, from)), Some(to)) = (self.tabs.moving_app, move_to) {
            if from_tab == index {
                self.tabs.move_app(&mut self.settings, index, from, to);
            }
        }
        self.tabs.moving_app = if released || !ui.input(|input| input.pointer.any_down()) {
            None
        } else {
            self.tabs.moving_app.filter(|(tab, _)| *tab == index)
        };

        if let Some(index) = launch {
            self.pending_launch = Some(self.apps[index].key.clone());
        }
        if let Some((index, choice)) = command {
            self.run_app_command(index, choice);
        }
    }

    /// A small chip under the pointer naming the app being dragged, and the
    /// tab it would land on.
    fn draw_drag_ghost(&mut self, ctx: &egui::Context) {
        let Some(key) = self.tabs.drag.clone() else {
            return;
        };
        let Some(app) = self.apps.iter().find(|app| app.key == key) else {
            return;
        };
        let Some(pointer) = ctx.pointer_latest_pos() else {
            return;
        };

        let theme = self.theme;
        let icon = self.icons.get(&key).cloned();
        let screen = ctx.screen_rect();
        let target = self
            .tabs
            .drag_hover
            .and_then(|index| self.settings.tabs.get(index))
            .map(|tab| tab.name.clone());
        let origin = egui::pos2(
            (pointer.x + 16.0).min(screen.right() - 240.0),
            (pointer.y + 16.0).min(screen.bottom() - 44.0),
        );

        egui::Area::new(Id::new("rostod_drag_chip"))
            .order(egui::Order::Tooltip)
            .fixed_pos(origin)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme.popup)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (icon_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                            draw_icon(ui.painter(), &theme, app, icon.as_ref(), icon_rect, 18.0);
                            ui.label(RichText::new(&app.name).size(12.0).color(theme.text));
                            if let Some(name) = &target {
                                ui.label(
                                    RichText::new(format!("→ {name}"))
                                        .size(12.0)
                                        .color(theme.accent),
                                );
                            }
                        });
                    });
            });
    }

    /// The searchable app list behind a tab's "+ Add apps" button.
    fn draw_tab_picker(&mut self, ctx: &egui::Context) {
        let Some((tab_index, anchor)) = self.tabs.picker else {
            return;
        };
        if tab_index >= self.settings.tabs.len() {
            self.tabs.picker = None;
            return;
        }

        let theme = self.theme;
        let strong = FontFamily::Name("strong".into());
        let screen = ctx.screen_rect();
        let width = 300.0;
        let origin = egui::pos2(
            anchor
                .x
                .min(screen.right() - width - 12.0)
                .max(screen.left() + 12.0),
            (anchor.y + 4.0).min(screen.bottom() - 160.0),
        );
        let tab_name = self.settings.tabs[tab_index].name.clone();
        let members = self.settings.tabs[tab_index].apps.clone();
        let query = self.tabs.picker_query.trim().to_lowercase();
        let rows: Vec<usize> = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, app)| query.is_empty() || app.name_lower.contains(&query))
            .map(|(index, _)| index)
            .collect();

        let mut toggle: Option<usize> = None;
        let mut inside = Rect::NOTHING;

        egui::Area::new(Id::new("rostod_tab_picker"))
            .order(egui::Order::Foreground)
            .fixed_pos(origin)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme.popup)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .show(ui, |ui| {
                        ui.set_min_width(width - 24.0);
                        ui.label(
                            RichText::new(format!("Add to {tab_name}"))
                                .font(FontId::new(13.0, strong.clone()))
                                .color(theme.text),
                        );
                        ui.add_space(4.0);
                        let field = ui.add(
                            egui::TextEdit::singleline(&mut self.tabs.picker_query)
                                .hint_text("Find an app")
                                .desired_width(f32::INFINITY)
                                .font(FontId::proportional(12.5)),
                        );
                        // Clicking a row takes focus away, and the picker owns
                        // the keyboard while it is open, so take it back.
                        field.request_focus();
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical()
                            .id_salt("rostod_tab_picker_list")
                            .max_height(260.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if rows.is_empty() {
                                    ui.label(
                                        RichText::new("No apps match").size(12.0).color(theme.dim),
                                    );
                                    return;
                                }
                                for &index in &rows {
                                    let app = &self.apps[index];
                                    let icon = self.icons.get(&app.key).cloned();
                                    let added = members.iter().any(|key| key == &app.key);
                                    let response = picker_row(
                                        ui,
                                        &theme,
                                        app,
                                        icon.as_ref(),
                                        added,
                                        width - 24.0,
                                    );
                                    if response.clicked() {
                                        toggle = Some(index);
                                    }
                                }
                            });
                        inside = ui.min_rect();
                    });
            });

        if let Some(index) = toggle {
            let key = self.apps[index].key.clone();
            if members.iter().any(|member| member == &key) {
                self.settings.tab_remove_app(tab_index, &key);
            } else {
                self.settings.tab_add_app(tab_index, &key);
            }
            settings::save(&self.settings);
            return;
        }

        if self.tabs.picker_opened.elapsed() > Duration::from_millis(150)
            && ctx.input(|input| input.pointer.any_pressed())
        {
            if let Some(pointer) = ctx.pointer_latest_pos() {
                if !inside.expand(6.0).contains(pointer) {
                    self.tabs.picker = None;
                }
            }
        }
    }

    /// The Pinned section, fixed above the scrolling All area.
    fn draw_pinned_block(
        &mut self,
        ui: &mut egui::Ui,
        rows: &[Row],
        pinned_total: usize,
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
                        "Show fewer ▲"
                    } else {
                        "Show all ▼"
                    };
                    let button =
                        egui::Button::new(RichText::new(label).size(13.0).color(theme.text))
                            .frame(false);
                    if ui.add(button).clicked() {
                        actions.toggle_pins = true;
                    }
                });
            }
        });
        ui.add_space(4.0);

        // Expanded pins can outgrow the window; the block then takes everything
        // above a floor kept for All and scrolls the rest, so "Show all" really
        // does reveal more rows than the collapsed two.
        let content_height: f32 = grid.iter().map(|row| row.height + PIN_GAP).sum();
        let limit = (ui.available_height() - ALL_FLOOR_H).max(PIN_H);
        let height = content_height.min(limit);
        if height <= 0.0 {
            return;
        }

        let content_width = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt("rostod_pinned")
            .max_height(height)
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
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
                                        PinVisual {
                                            selected,
                                            dragging,
                                            grouping,
                                        },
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

                                    let is_pinned = self.settings.is_pinned(&key);
                                    let can_remove = self.uninstallable_keys.contains(&app.key);
                                    response.context_menu(|ui| {
                                        if let Some(command) = app_menu(
                                            ui,
                                            app,
                                            is_pinned,
                                            true,
                                            can_remove,
                                            &self.settings.tabs,
                                            false,
                                        ) {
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
                                        ui, &theme, name, &icons, width, selected, grouping,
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
                                        actions.open_folder =
                                            Some((name.clone(), keys, response.rect.left_bottom()));
                                    }
                                    if selected && self.scroll_to_selected && !scrolled {
                                        response.scroll_to_me(Some(Align::Center));
                                        scrolled = true;
                                    }
                                    if self.drag_pin.is_some() && response.contains_pointer() {
                                        self.drop_target = Some(DropTarget::Folder(name.clone()));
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

                        let tile = (width - 24.0 - GAP * (cols as f32 - 1.0)) / cols as f32 - 1.0;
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
                                                PinVisual::default(),
                                            );
                                            if response.clicked() {
                                                launch = Some(index);
                                            }
                                            let pinned = self.settings.is_pinned(&app.key);
                                            let can_remove =
                                                self.uninstallable_keys.contains(&app.key);
                                            response.context_menu(|ui| {
                                                if let Some(command) = app_menu(
                                                    ui,
                                                    app,
                                                    pinned,
                                                    false,
                                                    can_remove,
                                                    &self.settings.tabs,
                                                    false,
                                                ) {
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
        let anchor = self
            .view_menu_anchor
            .unwrap_or_else(|| egui::pos2(screen.right() - 24.0, screen.top() + 120.0));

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
                Ok(entries) => self.pending_sync = Some(entries),
                Err(reason) => {
                    self.importing = false;
                    self.sync_status = Some(reason);
                }
            }
        }

        if self.pending_sync.is_none() {
            return;
        }
        // Packaged pins need the UWP list, which arrives a moment after launch.
        if self.store_rx.is_some() {
            self.sync_status = Some("Reading the Start menu…".to_string());
            return;
        }
        let entries = self.pending_sync.take().unwrap_or_default();
        let keys = sync::match_entries(&entries, &self.apps);
        self.settings.pins = keys.iter().cloned().map(Pin::App).collect();
        // Only a real import counts as one, so a failed match retries next start.
        if !keys.is_empty() {
            self.settings.pins_imported = true;
        }
        self.importing = false;
        settings::save(&self.settings);
        self.sync_status = Some(format!(
            "Imported {} of {} pinned apps from the Start menu.",
            keys.len(),
            entries.len()
        ));
    }

    /// Read the Start layout on a thread; `Export-StartLayout` takes a moment.
    fn start_sync(&mut self, ctx: &egui::Context) {
        let tx = self.sync_tx.clone();
        let ctx = ctx.clone();
        self.importing = true;
        self.sync_status = Some("Reading the Start menu…".to_string());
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
        let mut theme_mode = self.settings.theme;
        let mut accent = self.settings.accent.clone();
        let mut hotkey_choice = self.settings.hotkey.clone();
        let mut start_at_login = self.start_at_login;
        let mut expanded: Option<bool> = None;
        let mut sync_requested = false;
        let mut rescan_requested = false;
        let mut restore: Option<String> = None;
        let mut pin_requested = false;
        let mut quit_requested = false;
        let mut close_requested = false;
        let mut inside = Rect::NOTHING;
        let mut anchor = self.settings.anchor;
        let mut handle_choice = self.settings.handle;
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
                                // Hold the pane open at one height so switching pages
                                // does not resize (and shift) the whole panel.
                                ui.set_min_height(body_h);
                                egui::ScrollArea::vertical()
                                    .max_height(body_h)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| match page {
                                        PrefPage::General => {
                                            pref_section(ui, &theme, &strong, "Pins", true);
                                            let mut show_all = self.settings.pins_expanded;
                                            pref_row(ui, &theme, "Show all pins by default", |ui| {
                                                if ui
                                                    .checkbox(&mut show_all, RichText::new(""))
                                                    .changed()
                                                {
                                                    expanded = Some(show_all);
                                                }
                                            });
                                            ui.add_space(6.0);
                                            pref_row(ui, &theme, "Pinned apps", |ui| {
                                                let sync = ui.add(
                                                    egui::Button::new(
                                                        RichText::new("Import from Start menu")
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
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(
                                                    "Copies the apps you have pinned to the Windows Start menu into Rostod, replacing the pins here.",
                                                )
                                                .size(10.5)
                                                .color(theme.dim),
                                            );
                                            if let Some(status) = &self.sync_status {
                                                ui.add_space(4.0);
                                                ui.label(
                                                    RichText::new(status)
                                                        .size(11.0)
                                                        .color(theme.dim),
                                                );
                                            }

                                            pref_section(ui, &theme, &strong, "Apps", false);
                                            pref_row(ui, &theme, "Installed apps", |ui| {
                                                let rescan = ui.add(
                                                    egui::Button::new(
                                                        RichText::new("Rescan")
                                                            .size(12.0)
                                                            .color(theme.text),
                                                    )
                                                    .fill(theme.surface)
                                                    .stroke(Stroke::new(1.0_f32, theme.border))
                                                    .rounding(Rounding::same(6.0))
                                                    .min_size(Vec2::new(0.0, 24.0)),
                                                );
                                                if rescan.clicked() {
                                                    rescan_requested = true;
                                                }
                                            });
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(
                                                    "Re-reads the apps installed on this PC and redraws their icons, so a newly installed app appears and an updated one stops showing its old icon.",
                                                )
                                                .size(10.5)
                                                .color(theme.dim),
                                            );

                                            pref_section(ui, &theme, &strong, "Hidden apps", false);
                                            if self.settings.hidden.is_empty() {
                                                ui.label(
                                                    RichText::new(
                                                        "None. Right-click an app and choose Remove from Rostod to take it out of the panel.",
                                                    )
                                                    .size(10.5)
                                                    .color(theme.dim),
                                                );
                                            } else {
                                                for gone in &self.settings.hidden {
                                                    pref_row(ui, &theme, &gone.name, |ui| {
                                                        let show = ui.add(
                                                            egui::Button::new(
                                                                RichText::new("Restore")
                                                                    .size(12.0)
                                                                    .color(theme.text),
                                                            )
                                                            .fill(theme.surface)
                                                            .stroke(Stroke::new(
                                                                1.0_f32,
                                                                theme.border,
                                                            ))
                                                            .rounding(Rounding::same(6.0))
                                                            .min_size(Vec2::new(0.0, 22.0)),
                                                        );
                                                        if show.clicked() {
                                                            restore = Some(gone.key.clone());
                                                        }
                                                    });
                                                    ui.add_space(2.0);
                                                }
                                            }

                                            pref_section(ui, &theme, &strong, "Placement", false);
                                            pref_row(ui, &theme, "Position", |ui| {
                                                egui::ComboBox::from_id_salt("rostod_anchor")
                                                    .selected_text(
                                                        RichText::new(anchor.label()).size(12.0),
                                                    )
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
                                                    .selected_text(
                                                        RichText::new(monitor_label.clone())
                                                            .size(12.0),
                                                    )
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

                                            ui.add_space(6.0);
                                            pref_row(ui, &theme, "Handle", |ui| {
                                                egui::ComboBox::from_id_salt("rostod_handle")
                                                    .selected_text(
                                                        RichText::new(handle_choice.label())
                                                            .size(12.0),
                                                    )
                                                    .width(124.0)
                                                    .show_ui(ui, |ui| {
                                                        for option in Handle::ALL {
                                                            ui.selectable_value(
                                                                &mut handle_choice,
                                                                option,
                                                                option.label(),
                                                            );
                                                        }
                                                    });
                                            });
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(
                                                    "A small grab handle on the docked edge opens the panel while it is closed. On hover keeps it hidden until the pointer comes near; a floating panel has none.",
                                                )
                                                .size(10.5)
                                                .color(theme.dim),
                                            );

                                            pref_section(ui, &theme, &strong, "Taskbar", false);
                                            pref_row(ui, &theme, "Taskbar icon", |ui| {
                                                let waiting = self.pin_request.is_some();
                                                let label = if waiting {
                                                    "Waiting for Windows…"
                                                } else {
                                                    "Pin Rostod"
                                                };
                                                let pin = ui.add(
                                                    egui::Button::new(
                                                        RichText::new(label)
                                                            .size(12.0)
                                                            .color(theme.text),
                                                    )
                                                    .fill(theme.surface)
                                                    .stroke(Stroke::new(1.0_f32, theme.border))
                                                    .rounding(Rounding::same(6.0))
                                                    .min_size(Vec2::new(0.0, 24.0)),
                                                );
                                                if pin.clicked() && !waiting {
                                                    pin_requested = true;
                                                }
                                            });
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(self.pin_note.as_deref().unwrap_or(
                                                    "Windows asks before adding the icon. It stays on the taskbar and opens this menu.",
                                                ))
                                                .size(10.5)
                                                .color(theme.dim),
                                            );

                                            pref_section(ui, &theme, &strong, "Settings", false);
                                            if let Some(note) = &self.settings_note {
                                                ui.label(
                                                    RichText::new(note)
                                                        .size(10.5)
                                                        .color(theme.text),
                                                );
                                                ui.add_space(4.0);
                                            }
                                            ui.label(
                                                RichText::new(
                                                    match (settings::path(), settings::local_folder()) {
                                                        (Some(prefs), Some(local)) => format!(
                                                            "Preferences are saved in {}. Window placement and the backups are kept on this PC in {}. Before each write Rostod keeps the profile it replaces as settings.bak, and the one from before this version's first save as settings.<version>.bak; no release or uninstall removes either.",
                                                            prefs.display(),
                                                            local.display()
                                                        ),
                                                        _ => "Preferences are saved under %APPDATA%\\Rostod; window placement and backups under %LOCALAPPDATA%\\Rostod.".to_string(),
                                                    },
                                                )
                                                .size(10.5)
                                                .color(theme.dim),
                                            );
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
            // Syncing means catching up with Windows, and after an OS reload
            // that includes the apps themselves: the shortcuts and the Store
            // list have both moved on since the panel was opened.
            self.rescan_now(false);
            self.start_sync(ctx);
        }
        if rescan_requested {
            self.rescan_now(true);
        }
        if let Some(key) = restore {
            self.settings.show_app(&key);
            settings::save(&self.settings);
            self.rescan_now(false);
        }
        if pin_requested {
            self.request_pin();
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
        if handle_choice != self.settings.handle {
            self.settings.handle = handle_choice;
            settings::save(&self.settings);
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
                self.startup_note = Some(format!(
                    "Rostod could not change the sign-in entry: {error}"
                ));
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
    /// It covers the list, greys out letters that have no apps, and a Back
    /// link returns to the list.
    fn draw_letter_panel(&mut self, ctx: &egui::Context) {
        if !self.letter_panel || self.list_rect == Rect::NOTHING {
            return;
        }

        let theme = self.theme;
        let rect = self.list_rect;
        let mut chosen: Option<char> = None;
        let mut back = false;

        egui::Area::new(Id::new("rostod_letters"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                egui::Frame::none().fill(theme.panel).show(ui, |ui| {
                    ui.set_min_size(rect.size());
                    ui.set_max_size(rect.size());

                    let link = egui::Button::new(
                        RichText::new("‹ Back").size(13.0).color(theme.accent_fg()),
                    )
                    .frame(false);
                    if ui.add(link).clicked() {
                        back = true;
                    }
                    ui.add_space(10.0);

                    const COLS: usize = 4;
                    let cell = Vec2::new(rect.width() / COLS as f32, 46.0);
                    let letters: Vec<char> = std::iter::once('#').chain('A'..='Z').collect();
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    for row in letters.chunks(COLS) {
                        ui.horizontal(|ui| {
                            for &letter in row {
                                let present = self.letters_present.contains(&letter);
                                let (area, response) = ui.allocate_exact_size(
                                    cell,
                                    if present {
                                        Sense::click()
                                    } else {
                                        Sense::hover()
                                    },
                                );
                                if present && response.hovered() {
                                    ui.painter().rect_filled(
                                        area.shrink(2.0),
                                        Rounding::same(4.0),
                                        theme.surface,
                                    );
                                }
                                ui.painter().text(
                                    area.center(),
                                    Align2::CENTER_CENTER,
                                    letter.to_string(),
                                    FontId::proportional(18.0),
                                    if present {
                                        theme.text
                                    } else {
                                        theme.dim.gamma_multiply(0.5)
                                    },
                                );
                                if present && response.clicked() {
                                    chosen = Some(letter);
                                }
                            }
                        });
                    }
                });
            });

        if let Some(letter) = chosen {
            self.scroll_to_letter = Some(letter);
            self.scroll_to_selected = false;
            self.letter_panel = false;
        } else if back {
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
            self._tray = tray::install(ctx.clone(), self.show_requested.clone());
        }
        self.pump_hotkey(ctx);
        self.pump_pin_request(ctx);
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
        self.track_size(ctx);
        self.handle_focus(ctx);

        // A tab page draws its own grid; Start's plan is not needed there.
        let plan = if self.tabs.active.is_some() {
            Plan::empty()
        } else {
            let results = self.results();
            let query_active = !self.query.trim().is_empty();
            let pinned = self.pinned_cells();
            Plan::build(
                &results,
                &self.apps,
                self.settings.view,
                &pinned,
                self.settings.pins_expanded,
                &self.folders_expanded,
                query_active,
            )
        };
        if self.selected >= plan.len() {
            self.selected = plan.len().saturating_sub(1);
        }

        self.handle_keys(ctx, &plan);
        self.draw(ctx, &plan);
        self.sync_handle(ctx);

        if let Some(key) = self.pending_launch.take() {
            // The list may have been rebuilt since the click, so look the app up
            // by its stable key rather than trusting the old position.
            match self.apps.iter().position(|app| app.key == key) {
                // A click that Windows refuses keeps the panel open and says
                // why, instead of closing on nothing.
                Some(index) => match context::launch(&self.apps[index]) {
                    Ok(()) => {
                        self.launch_note = None;
                        self.hide(ctx);
                    }
                    Err(reason) => self.launch_note = Some(reason),
                },
                None => self.hide(ctx),
            }
        }

        // Keeps the theme in sync with Windows while the menu is open.
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

/// How an app row in the All list is drawn right now.
#[derive(Clone, Copy, Default)]
struct RowVisual {
    selected: bool,
    /// Start's list puts a hairline under each row; the search grid does not.
    divider: bool,
}

fn app_tile(
    ui: &mut egui::Ui,
    theme: &Theme,
    app: &AppEntry,
    icon: Option<&egui::TextureHandle>,
    width: f32,
    height: f32,
    visual: RowVisual,
) -> egui::Response {
    // Draggable so an app can be dropped onto a tab pill.
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let rounding = Rounding::same(6.0);
    let painter = ui.painter();

    if visual.selected {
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

    if visual.divider {
        painter.hline(
            egui::Rangef::new(rect.left(), rect.right()),
            rect.bottom() - 0.5,
            Stroke::new(1.0_f32, theme.border),
        );
    }

    response
}

/// An app tile in Start's All apps grid: icon and name together in the middle.
fn grid_tile(
    ui: &mut egui::Ui,
    theme: &Theme,
    app: &AppEntry,
    icon: Option<&egui::TextureHandle>,
    width: f32,
    height: f32,
    selected: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let rounding = Rounding::same(6.0);
    let painter = ui.painter();

    if selected {
        painter.rect_filled(rect, rounding, theme.selection_fill());
        painter.rect_stroke(rect, rounding, theme.selection_stroke());
    } else if response.hovered() {
        painter.rect_filled(rect, rounding, theme.hover);
    }

    let icon_size = 32.0;
    let lines = wrap_label(&app.name, width, 2);
    let label_height = 15.0 * lines.len() as f32;
    let gap = 5.0;
    let top = rect.center().y - (icon_size + gap + label_height) * 0.5;
    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.center().x, top + icon_size * 0.5),
        Vec2::splat(icon_size),
    );
    draw_icon(painter, theme, app, icon, icon_rect, icon_size);

    let first = top + icon_size + gap + 7.5;
    for (index, line) in lines.iter().enumerate() {
        painter.text(
            egui::pos2(rect.center().x, first + index as f32 * 15.0),
            Align2::CENTER_CENTER,
            line,
            FontId::proportional(12.0),
            theme.text,
        );
    }

    response
}

/// How a pinned tile is drawn right now.
#[derive(Clone, Copy, Default)]
struct PinVisual {
    selected: bool,
    dragging: bool,
    grouping: bool,
}

/// Pinned apps sit in a grid of vertical tiles, icon above label.
fn pinned_tile(
    ui: &mut egui::Ui,
    theme: &Theme,
    app: &AppEntry,
    icon: Option<&egui::TextureHandle>,
    width: f32,
    visual: PinVisual,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, PIN_H), Sense::click_and_drag());
    let rounding = Rounding::same(6.0);
    let painter = ui.painter();

    if visual.dragging || visual.grouping {
        // Outlined while lifted, and when it would swallow the pin on drop.
        painter.rect_filled(rect, rounding, theme.selection_fill());
        painter.rect_stroke(rect, rounding, theme.selection_stroke());
    } else if visual.selected {
        painter.rect_filled(rect, rounding, theme.selection_fill());
        painter.rect_stroke(rect, rounding, theme.selection_stroke());
    } else if response.hovered() {
        painter.rect_filled(rect, rounding, theme.hover);
    }

    let icon_size = 32.0;
    let lines = wrap_label(&app.name, width, 2);
    let label_height = 16.0 * lines.len() as f32;
    let gap = 6.0;
    let top = rect.center().y - (icon_size + gap + label_height) * 0.5;
    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.center().x, top + icon_size * 0.5),
        Vec2::splat(icon_size),
    );
    draw_icon(painter, theme, app, icon, icon_rect, icon_size);

    let first = top + icon_size + gap + 8.0;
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

/// The handle's own frame: a nub that slides out of the panel's docked edge
/// when the pointer comes to it, and opens the panel when it is clicked.
fn draw_handle(ctx: &egui::Context, class: egui::ViewportClass, view: &Arc<Mutex<HandleView>>) {
    // A backend without windows of its own would draw the handle inside the
    // panel, where it has no business being.
    if class == egui::ViewportClass::Embedded {
        return;
    }
    let Ok(mut view) = view.lock() else {
        return;
    };
    let (theme, anchor, nub) = (view.theme, view.anchor, view.nub);
    if nub == Rect::NOTHING {
        return;
    }

    // Entering the window pulls the nub out; leaving tucks it away again. The
    // pointer is asked for directly, because a window that is never focused can
    // go without a pointer-leave event and then hover forever.
    let hovered = ctx.input(|input| input.pointer.hover_pos()).is_some();
    let hot = pointer_over_window(ctx).unwrap_or(hovered);
    let goal = if view.mode == Handle::Always || hot {
        1.0
    } else {
        0.0
    };
    let step = ctx.input(|input| input.stable_dt).min(0.1) * 9.0;
    if view.out < goal {
        view.out = (view.out + step).min(goal);
    } else if view.out > goal {
        view.out = (view.out - step).max(goal);
    }
    let out = view.out;
    if (out - goal).abs() > 0.001 {
        ctx.request_repaint();
    } else if view.mode == Handle::Hover && out > 0.0 {
        // Look again shortly while the nub is out, so it goes back in even if
        // the window never hears that the pointer left it.
        ctx.request_repaint_after(Duration::from_millis(80));
    }

    let mut open = false;
    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(Color32::TRANSPARENT))
        .show(ctx, |ui| {
            let (_, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if out > 0.01 {
                let bar = handle_bar(nub, anchor, out);
                let rounding = handle_rounding(anchor);
                let fill = if response.hovered() {
                    theme.accent
                } else {
                    theme.panel
                };
                ui.painter().rect_filled(bar, rounding, fill);
                ui.painter()
                    .rect_stroke(bar, rounding, Stroke::new(1.0_f32, theme.border));
            }
            open = response.clicked();
        });

    if open {
        view.show.store(true, Ordering::Relaxed);
        // A hidden panel is not repainted, so it has to be shown directly
        // before its frames resume, exactly as the hotkey does it.
        single::raise_primary_window();
        view.panel.request_repaint();
    }
}

/// Whether the mouse pointer is physically inside this window, in the points it
/// is laid out in. `None` when the window's own geometry is not known yet.
fn pointer_over_window(ctx: &egui::Context) -> Option<bool> {
    let (x, y) = monitors::cursor_pos()?;
    let info = ctx.input(|input| input.viewport().clone());
    let rect = info.outer_rect?;
    let scale = info.native_pixels_per_point?;
    let min = rect.min * scale;
    let max = rect.max * scale;
    Some((x as f32) >= min.x && (x as f32) < max.x && (y as f32) >= min.y && (y as f32) < max.y)
}

/// The part of the nub that is showing: it slides out of the panel's edge, so
/// the end against the screen edge is the last to appear.
fn handle_bar(nub: Rect, anchor: Anchor, out: f32) -> Rect {
    let out = out.clamp(0.0, 1.0);
    match anchor {
        Anchor::Left => Rect::from_min_max(
            egui::pos2(nub.max.x - nub.width() * out, nub.min.y),
            nub.max,
        ),
        Anchor::Right => Rect::from_min_max(
            nub.min,
            egui::pos2(nub.min.x + nub.width() * out, nub.max.y),
        ),
        Anchor::Top => Rect::from_min_max(
            egui::pos2(nub.min.x, nub.max.y - nub.height() * out),
            nub.max,
        ),
        Anchor::Bottom => Rect::from_min_max(
            nub.min,
            egui::pos2(nub.max.x, nub.min.y + nub.height() * out),
        ),
        Anchor::Center => nub,
    }
}

/// Rounded on the end that points at the desktop and square where it meets the
/// panel, so it reads as part of it.
fn handle_rounding(anchor: Anchor) -> Rounding {
    let r = 5.0;
    match anchor {
        Anchor::Left => Rounding {
            nw: r,
            sw: r,
            ..Rounding::ZERO
        },
        Anchor::Right => Rounding {
            ne: r,
            se: r,
            ..Rounding::ZERO
        },
        Anchor::Top => Rounding {
            nw: r,
            ne: r,
            ..Rounding::ZERO
        },
        Anchor::Bottom => Rounding {
            sw: r,
            se: r,
            ..Rounding::ZERO
        },
        Anchor::Center => Rounding::ZERO,
    }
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
    let top = rect.center().y - (block + 6.0 + 16.0) * 0.5;
    let left = rect.center().x - block * 0.5;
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
        egui::pos2(rect.center().x, top + block + 6.0 + 8.0),
        Align2::CENTER_CENTER,
        shorten(name, budget),
        FontId::proportional(12.0),
        theme.text,
    );

    response
}

/// A folder glyph in Start's warm yellow; Rostod has no folder icon to load.
fn draw_folder_icon(painter: &egui::Painter, rect: Rect) {
    let paper = Color32::from_rgb(0xF2, 0xC2, 0x4E);
    let edge = Color32::from_rgb(0xCE, 0x9C, 0x24);
    let tab = Rect::from_min_size(
        egui::pos2(rect.left(), rect.top() + rect.height() * 0.16),
        Vec2::new(rect.width() * 0.44, rect.height() * 0.3),
    );
    let body = Rect::from_min_max(
        egui::pos2(rect.left(), rect.top() + rect.height() * 0.3),
        egui::pos2(rect.right(), rect.bottom() - rect.height() * 0.04),
    );
    painter.rect_filled(tab, Rounding::same(2.0), edge);
    painter.rect_filled(body, Rounding::same(2.5), paper);
}

/// A Start Menu folder row: its folder icon and name, with a small chevron
/// saying whether the folder is open.
fn folder_tile(
    ui: &mut egui::Ui,
    theme: &Theme,
    name: &str,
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
    draw_folder_icon(painter, icon_rect);

    let text_x = icon_rect.right() + 11.0;
    let budget = ((rect.right() - text_x - 26.0) / 6.9).max(4.0) as usize;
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
        if expanded { "▲" } else { "▼" },
        FontId::proportional(9.0),
        theme.dim,
    );
    painter.hline(
        egui::Rangef::new(rect.left(), rect.right()),
        rect.bottom() - 0.5,
        Stroke::new(1.0_f32, theme.border),
    );

    response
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

/// One tab in the strip; the active one carries the selection fill.
fn tab_pill(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    active: bool,
    dropping: bool,
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::proportional(12.5),
        if active { theme.text } else { theme.dim },
    );
    // While an app is carried, each pill grows a plus so it reads as a target.
    let extra = if dropping { 12.0 } else { 0.0 };
    let size = Vec2::new(galley.size().x + 22.0 + extra, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let rounding = Rounding::same(11.0);
    let target = dropping && response.contains_pointer();
    if active {
        ui.painter()
            .rect_filled(rect, rounding, theme.selection_fill());
    } else if dropping {
        // While an app is carried, every tab is a place it could land.
        ui.painter()
            .rect_filled(rect, rounding, theme.selection_fill());
        ui.painter().rect_stroke(
            rect,
            rounding,
            Stroke::new(1.0_f32, theme.accent.gamma_multiply(0.45)),
        );
    } else if response.hovered() {
        ui.painter().rect_filled(rect, rounding, theme.hover);
    }
    if target {
        ui.painter().rect_filled(rect, rounding, theme.accent);
        ui.painter()
            .rect_stroke(rect, rounding, Stroke::new(1.5_f32, theme.accent));
    }
    let color = if target {
        theme.accent_fg()
    } else {
        theme.text
    };
    if dropping {
        ui.painter().text(
            egui::pos2(rect.left() + 9.0, rect.center().y),
            Align2::CENTER_CENTER,
            "+",
            FontId::proportional(13.0),
            if target {
                theme.accent_fg()
            } else {
                theme.accent
            },
        );
    }
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(12.5), color);
    ui.painter().galley(
        egui::pos2(
            rect.center().x + extra * 0.5 - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        color,
    );
    if target {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
    } else if dropping {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// A tab page's geometry at one size. Small matches Start's All-apps tiles
/// (32 px icons), and the larger two step up from there.
struct TileShape {
    columns: usize,
    icon: f32,
    height: f32,
}

impl TileShape {
    fn for_size(size: TabSize) -> Self {
        match size {
            TabSize::Small => Self {
                columns: 6,
                icon: 32.0,
                height: 92.0,
            },
            TabSize::Medium => Self {
                columns: 4,
                icon: 44.0,
                height: 112.0,
            },
            TabSize::Large => Self {
                columns: 3,
                icon: 56.0,
                height: 128.0,
            },
        }
    }
}

/// A tab's tile: a large icon above the name, in its own card. Draggable, so
/// the page can be arranged by hand.
fn tab_tile(
    ui: &mut egui::Ui,
    theme: &Theme,
    app: &AppEntry,
    icon: Option<&egui::TextureHandle>,
    width: f32,
    shape: &TileShape,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, shape.height), Sense::click_and_drag());
    let rounding = Rounding::same(6.0);
    let painter = ui.painter();
    // Like Start's All apps grid: no card, just a hover wash. A permanent fill
    // would leave a white box around every icon.
    if response.hovered() {
        painter.rect_filled(rect, rounding, theme.hover);
    }

    let lines = wrap_label(&app.name, width, 2);
    let label_height = 15.0 * lines.len() as f32;
    let gap = 6.0;
    let top = rect.center().y - (shape.icon + gap + label_height) * 0.5;
    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.center().x, top + shape.icon * 0.5),
        Vec2::splat(shape.icon),
    );
    draw_icon(painter, theme, app, icon, icon_rect, shape.icon);

    let first = top + shape.icon + gap + 7.5;
    for (offset, line) in lines.iter().enumerate() {
        painter.text(
            egui::pos2(rect.center().x, first + offset as f32 * 15.0),
            Align2::CENTER_CENTER,
            line,
            FontId::proportional(12.0),
            theme.text,
        );
    }
    response
}

/// One row of a tab's Add apps list; the trailing mark says whether it is in
/// the tab already.
fn picker_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    app: &AppEntry,
    icon: Option<&egui::TextureHandle>,
    added: bool,
    width: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, Rounding::same(5.0), theme.hover);
    }

    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        Vec2::splat(18.0),
    );
    draw_icon(ui.painter(), theme, app, icon, icon_rect, 18.0);

    let text_x = icon_rect.right() + 8.0;
    let budget = ((rect.right() - text_x - 34.0) / 6.6).max(6.0) as usize;
    ui.painter().text(
        egui::pos2(text_x, rect.center().y),
        Align2::LEFT_CENTER,
        shorten(&app.name, budget),
        FontId::proportional(12.5),
        theme.text,
    );
    if added {
        // Drawn rather than typed: the bundled fonts have no check glyph.
        let center = egui::pos2(rect.right() - 13.0, rect.center().y);
        let stroke = Stroke::new(1.6_f32, theme.accent);
        ui.painter().line_segment(
            [
                egui::pos2(center.x - 4.0, center.y),
                egui::pos2(center.x - 1.0, center.y + 3.0),
            ],
            stroke,
        );
        ui.painter().line_segment(
            [
                egui::pos2(center.x - 1.0, center.y + 3.0),
                egui::pos2(center.x + 4.5, center.y - 3.5),
            ],
            stroke,
        );
    } else {
        ui.painter().text(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "+",
            FontId::proportional(13.0),
            theme.dim,
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(scale: f32) -> monitors::Monitor {
        monitors::Monitor {
            device: r"\\.\DISPLAY1".to_string(),
            primary: true,
            // 1920 x 1040 at 100%: a 1080p display less its taskbar.
            work: monitors::WorkArea {
                x: 0,
                y: 0,
                w: 1920,
                h: 1040,
            },
            scale,
        }
    }

    #[test]
    fn the_panel_stays_between_its_limits() {
        let display = monitor(1.0);

        assert_eq!(fit_size((200.0, 200.0), &display), (MIN_W, MIN_H));
        assert_eq!(fit_size((5000.0, 5000.0), &display), (MAX_W, MAX_H));
        // A size inside the limits is kept as it was dragged out.
        assert_eq!(fit_size((880.0, 720.0), &display), (880.0, 720.0));
    }

    #[test]
    fn a_smaller_monitor_caps_the_panel_before_the_limits_do() {
        // 1280 x 720 at 100% still leaves room for the full maximum.
        let small = monitors::Monitor {
            work: monitors::WorkArea {
                x: 0,
                y: 0,
                w: 1280,
                h: 720,
            },
            ..monitor(1.0)
        };
        assert_eq!(fit_size((5000.0, 5000.0), &small), (MAX_W, 720.0));

        // At 200% the same display has half the points to offer.
        assert_eq!(fit_size((5000.0, 5000.0), &monitor(2.0)), (960.0, 520.0));
    }
}
