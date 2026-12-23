//! The dock's window: a plain Win32 layered popup on a thread of its own.
//!
//! The picture is painted by `dockpaint` into a premultiplied bitmap and handed to `UpdateLayeredWindow`, so the
//! window has real per-pixel alpha with no toolkit in between. It runs its own message loop, and the desktop
//! capture and the icon loading it needs happen off its thread.
//!
//! What it shows is a launcher tile, which opens the pages, a menu button, and the apps on the page being shown.
//! The pages are the dock's own: they live in their own file, and the dock owns the list and everything done to
//! it: clicks, launching, the menus, the preferences and the summon shortcut are all handled here.
//!
//! The approach is MacDock's (MIT, https://github.com/GodrezJr2/MacDock).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_LBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetTimer,
    ShowWindow, TranslateMessage, UpdateLayeredWindow, IDC_ARROW, MA_NOACTIVATE, MSG,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_DROPFILES,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSW, WS_EX_ACCEPTFILES, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use rostod_core::apps::{self, AppEntry, Target};
use rostod_core::dock::{self as list_file, Dock as DockFile, Edge, Prefs};
use windows::Win32::UI::Shell::{
    DragFinish, DragQueryFileW, SHAppBarMessage, ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_QUERYPOS,
    ABM_REMOVE, ABM_SETPOS, ABN_POSCHANGED, APPBARDATA, HDROP,
};

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::context;
use crate::dockabout;
use crate::dockinput;
use crate::dockmenu::{self, Anchor, Item};
use crate::dockpaint::{self, Layout, BOTTOM};
use crate::dockprefs;
use crate::glass::Bgra;
use crate::icons::{self, Pixels};
use crate::log;
use crate::monitors::{self, WorkArea};
use crate::notice;
use crate::paths;
use crate::text;
use crate::wallpaper;
use crate::watch;

/// `WM_MOUSELEAVE`, which the headers keep in a part of the API the dock has no other use for.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Posted to the window when something it shows may have changed: a new place, or a change to the docked list.
const WM_SPEC: u32 = WM_APP + 1;
/// What the system was last told about the dock's reserved strip: at the top, how thick, and the monitor's
/// rectangle (left, top, right, bottom).
type BarSet = (bool, i32, (i32, i32, i32, i32));

/// What the shell sends an app bar when the bars or the work area change.
const WM_APPBAR: u32 = WM_APP + 2;
/// The summon shortcut was pressed.
const WM_SUMMON: u32 = WM_APP + 3;
/// Draw every icon again from the shell.
const WM_FRESH_ICONS: u32 = WM_APP + 4;
/// How long a summoned dock stays out while the pointer is elsewhere.
const SUMMON_MS: u64 = 5000;
/// The wallpaper may change (a slideshow), so the glass is made again now and then.
const REFRESH_TIMER: usize = 1;
const REFRESH_MS: u32 = 30_000;
/// Drives the hover animation, only while something is moving.
const ANIM_TIMER: usize = 2;
const ANIM_MS: u32 = 16;
/// How often the Start menu is checked for new or removed apps, and after how many checks the Store apps are read again.
/// How often the Start menu is looked at even when the system has reported nothing.
const SAFETY_POLL: Duration = Duration::from_secs(60);
/// How long the Start menu must be quiet before a burst of changes (an install) is read.
const SETTLE: Duration = Duration::from_millis(1500);
/// How often the Store apps are read again.
const STORE_EVERY: Duration = Duration::from_secs(300);
/// Looks at where the pointer is while the dock hides itself.
const AUTO_TIMER: usize = 3;
const AUTO_MS: u32 = 80;
/// Holding a scroll arrow: after `HOLD_DELAY_MS` the row scrolls an icon every `REPEAT_MS` until the button is let go.
const REPEAT_TIMER: usize = 4;
const REPEAT_MS: u32 = 50;
const HOLD_DELAY_MS: u128 = 350;
/// How fast the dock slides away and back, per second, and how long the pointer must be away before it goes.
const REVEAL_RATE: f32 = 11.0;
/// How fast the apps settle after a scroll, per second.
const SCROLL_RATE: f32 = 9.0;
const HIDE_DELAY_MS: u128 = 450;
/// How fast sizes follow their goal, per second (MacDock uses 17 for the magnification and 18 for the glow).
const FOLLOW_RATE: f32 = 17.0;
const GLOW_RATE: f32 = 18.0;
/// Points between the dock's window and the edge of the work area it sits on.
const MARGIN: f32 = 12.0;
/// Stands for the launcher among the items' keys; no app key can start with a NUL.
const LAUNCHER: &str = "\0launcher";
/// Likewise for the button that opens the dock's menu.
const MENU_BUTTON: &str = "\0menu";
/// What each place in the row is. The arrows are there only when the page has more apps than fit.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    /// Scroll the apps left.
    Prev,
    Launcher,
    Menu,
    /// An app: an index into the apps shown.
    App(usize),
    /// Scroll the apps right.
    Next,
}

impl Slot {
    /// The key its picture is kept under.
    fn key(self, apps: &[AppEntry]) -> String {
        match self {
            Slot::Prev => "\0prev".into(),
            Slot::Launcher => LAUNCHER.into(),
            Slot::Menu => MENU_BUTTON.into(),
            Slot::App(i) => apps.get(i).map_or_else(String::new, |e| e.key.clone()),
            Slot::Next => "\0next".into(),
        }
    }
}

/// The place in the row at item `item`.
fn slot_at(item: usize) -> Option<Slot> {
    STATE.with(|s| {
        s.borrow()
            .as_ref()
            .and_then(|st| st.slots.get(item).copied())
    })
}

/// Where in the row `slot` is (the launcher and the button are always somewhere).
fn item_of(slot: Slot) -> usize {
    STATE.with(|s| {
        s.borrow()
            .as_ref()
            .and_then(|st| st.slots.iter().position(|&x| x == slot))
            .unwrap_or(0)
    })
}

/// The docked app at item `item`.
fn entry_at(item: usize) -> Option<AppEntry> {
    STATE.with(|s| {
        let s = s.borrow();
        let st = s.as_ref()?;
        match st.slots.get(item)? {
            Slot::App(i) => st.entries.get(*i).cloned(),
            _ => None,
        }
    })
}

/// Room kept free at each side of the screen, in points (the share below is what usually limits the width).
const SIDE_MARGIN: f32 = 16.0;
/// Where the dock goes: a monitor's work area in physical px, and its scale (1.0 = 96 dpi).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub work: WorkArea,
    pub scale: f32,
}

/// The dock's pages and the apps it can be resolved against. Shared between the dock's thread and whoever edits it.
struct Shared {
    /// The pages, the apps on each, and which one is shown.
    file: DockFile,
    /// Every app the dock knows how to launch and draw: the Start menu's shortcuts, Store apps once they are found,
    /// and anything added from outside.
    known: Vec<AppEntry>,
    /// The dock file exists but could not be read: it is left alone, and saves go to `dock.new`.
    unreadable: bool,
}

/// Swap what one source (the Start menu's shortcuts, or the Store apps) gave before for what it gives now. `keys` are
/// the keys that source gave last time; anything else in `known` (a dropped file) stays, and an app already there
/// is not added twice.
fn replace_source(known: &mut Vec<AppEntry>, keys: &mut HashSet<String>, fresh: Vec<AppEntry>) {
    known.retain(|e| !keys.contains(&e.key));
    *keys = fresh.iter().map(|e| e.key.clone()).collect();
    let mut have: HashSet<String> = known.iter().map(|e| e.key.clone()).collect();
    for app in fresh {
        if have.insert(app.key.clone()) {
            known.push(app);
        }
    }
}

fn list_path() -> Option<std::path::PathBuf> {
    Some(paths::roaming_dir()?.join("dock"))
}

/// The saved dock, and whether the file was there but could not be read.
///
/// A file that is missing is a fresh dock. One that exists but will not open (a sharing violation from a
/// scanner or sync tool, a bad sector) must never be taken for a fresh one: the next save would replace the
/// user's pages with an empty list.
fn load_file() -> (DockFile, bool) {
    let Some(path) = list_path() else {
        return (DockFile::default(), false);
    };
    match std::fs::read(&path) {
        Ok(bytes) => (list_file::parse(&String::from_utf8_lossy(&bytes)), false),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (DockFile::default(), false),
        Err(_) => (DockFile::default(), true),
    }
}

/// Where a save goes: the file itself, or `dock.new` while the real one is unreadable, so it is left alone.
fn save_path(unreadable: bool) -> Option<std::path::PathBuf> {
    let path = list_path()?;
    Some(if unreadable {
        path.with_extension("new")
    } else {
        path
    })
}

/// Keep the file about to be replaced as `dock.bak` (and, once per version, `dock.<version>.bak`), in the
/// local folder, so a bad write can be undone by copying one back.
fn back_up(path: &std::path::Path) -> std::io::Result<()> {
    if !path.is_file() {
        return Ok(());
    }
    let Some(dir) = paths::local_dir() else {
        return Ok(());
    };
    std::fs::create_dir_all(&dir)?;
    std::fs::copy(path, dir.join("dock.bak"))?;
    let versioned = dir.join(format!("dock.{}.bak", env!("CARGO_PKG_VERSION")));
    if !versioned.exists() {
        std::fs::copy(path, versioned)?;
    }
    Ok(())
}

/// Whether the last save failed, so the user is told once when saving stops working, not at every change after.
static SAVE_FAILED: AtomicBool = AtomicBool::new(false);

fn save_file(file: &DockFile, unreadable: bool) {
    let Some(path) = save_path(unreadable) else {
        return;
    };
    match write_file(&path, file, unreadable) {
        Ok(()) => SAVE_FAILED.store(false, Ordering::Relaxed),
        Err(why) => {
            log::note("saving the dock", &why);
            if !SAVE_FAILED.swap(true, Ordering::Relaxed) {
                notice::show(format!(
                    "Rostod could not save your pages and apps ({why}).\n\nWhat you change now will be lost when \
                     Rostod closes. It will try again at your next change."
                ));
            }
        }
    }
}

fn write_file(path: &std::path::Path, file: &DockFile, unreadable: bool) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // The copy is a courtesy: a full or locked local folder must not stop the real file being saved.
    if !unreadable {
        if let Err(why) = back_up(path) {
            log::note("backing up the dock", &why);
        }
    }
    // Written beside the file and moved over it, so a crash cannot leave half a file.
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, list_file::render(file))?;
    std::fs::rename(&temp, path)
}

/// What putting an app on another page does to the page it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    /// Leave it on the page it came from too.
    Copy,
    /// Take it off the page it came from.
    Move,
}

/// A way to ask the dock about, and change, its list from any thread.
#[derive(Clone)]
pub struct Handle {
    shared: Arc<Mutex<Shared>>,
    hwnd: Arc<AtomicIsize>,
}

static GLOBAL: OnceLock<Handle> = OnceLock::new();

/// The running dock's handle, if one was started.
pub fn global() -> Option<Handle> {
    GLOBAL.get().cloned()
}

impl Handle {
    /// The dock's preferences.
    pub fn prefs(&self) -> Prefs {
        self.shared
            .lock()
            .map(|s| s.file.prefs.clone())
            .unwrap_or_default()
    }

    /// Change the dock's preferences.
    pub fn set_prefs(&self, prefs: Prefs) {
        self.edit(|s| {
            let changed = s.file.prefs != prefs;
            s.file.prefs = prefs;
            changed
        });
    }

    /// Whether the app with this key is on the page being shown.
    pub fn docked(&self, key: &str) -> bool {
        self.shared.lock().map(|s| s.file.has(key)).unwrap_or(false)
    }

    /// Put an app at the end of the page being shown.
    pub fn add(&self, entry: &AppEntry) {
        self.edit(|s| {
            if !s.known.iter().any(|e| e.key == entry.key) {
                s.known.push(entry.clone());
            }
            let page = s.file.current;
            s.file.add(page, &entry.key)
        });
    }

    /// Take an app off the page being shown (it stays on any other page it is on).
    pub fn remove(&self, key: &str) {
        self.edit(|s| {
            let page = s.file.current;
            s.file.remove(page, key)
        });
    }

    /// Show page `page`.
    pub fn switch_to(&self, page: usize) {
        self.edit(|s| {
            let changed = page < s.file.pages.len() && s.file.current != page;
            if changed {
                s.file.current = page;
            }
            changed
        });
    }

    /// Add an empty page and show it.
    pub fn new_page(&self) {
        self.edit(|s| {
            s.file.new_page();
            true
        });
    }

    /// Put an app on page `page` as well (`Copy`), or instead of the page being shown (`Move`).
    pub fn send_to(&self, key: &str, page: usize, how: Transfer) {
        self.edit(|s| {
            let from = s.file.current;
            if page >= s.file.pages.len() || page == from {
                return false;
            }
            let added = s.file.add(page, key);
            let removed = how == Transfer::Move && s.file.remove(from, key);
            added || removed
        });
    }

    /// Rename the page being shown.
    pub fn rename_current_page(&self, name: &str) {
        self.edit(|s| {
            let page = s.file.current;
            s.file.rename_page(page, name)
        });
    }

    /// Delete the page being shown, unless it is the only one.
    pub fn delete_current_page(&self) {
        self.edit(|s| {
            let page = s.file.current;
            s.file.delete_page(page)
        });
    }

    /// Every app the dock knows, by name.
    pub fn catalogue(&self) -> Vec<AppEntry> {
        let mut all: Vec<AppEntry> = self
            .shared
            .lock()
            .map(|s| s.known.clone())
            .unwrap_or_default();
        all.sort_by(|a, b| a.name_lower.cmp(&b.name_lower));
        all
    }

    /// The pages' names and the shown one's place.
    pub fn pages(&self) -> (Vec<String>, usize) {
        self.shared
            .lock()
            .map(|s| {
                (
                    s.file.pages.iter().map(|t| t.name.clone()).collect(),
                    s.file.current,
                )
            })
            .unwrap_or_default()
    }

    /// Change the file under the lock; if `change` says it did, save it and have the window draw again.
    fn edit(&self, change: impl FnOnce(&mut Shared) -> bool) {
        let changed = self
            .shared
            .lock()
            .map(|mut s| {
                let changed = change(&mut s);
                if changed {
                    save_file(&s.file, s.unreadable);
                }
                changed
            })
            .unwrap_or(false);
        if changed {
            self.poke();
        }
    }

    /// Bring the dock forward: out of hiding, with its page menu open (what the shortcut does).
    pub fn summon(&self) {
        self.post(WM_SUMMON);
    }

    /// Throw the cached icons away and draw every one again from the shell.
    pub fn refresh_icons(&self) {
        icons::clear();
        self.post(WM_FRESH_ICONS);
    }

    /// Close the dock's window and wait until it is gone, so what it reserved on the screen is given back.
    pub fn close(&self) {
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            // SAFETY: `hwnd` is the dock's own window, which stays valid until it is destroyed (the handle is
            // cleared then). `WM_CLOSE` carries no pointers, and the window's thread handles it.
            unsafe {
                let _ = SendMessageW(
                    HWND(hwnd as *mut _),
                    WM_CLOSE,
                    Some(WPARAM(0)),
                    Some(LPARAM(0)),
                );
            }
        }
    }

    /// Ask the window to draw again.
    fn poke(&self) {
        self.post(WM_SPEC);
        // Before the window exists it draws once it is up.
    }

    /// Post `message` (one that carries no data) to the dock's window; nothing happens before the window exists
    /// or after it is gone.
    fn post(&self, message: u32) {
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            // SAFETY: `hwnd` was stored from the dock's own window and is zeroed when that window is destroyed.
            // `PostMessageW` may be called from any thread, and the message carries no pointers.
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), message, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// The running dock window. Dropping it closes the window.
pub struct Dock {
    handle: Handle,
}

impl Dock {
    /// Start the window's thread; the dock shows as soon as it is up.
    pub fn start() -> Dock {
        let (file, unreadable) = load_file();
        let handle = Handle {
            shared: Arc::new(Mutex::new(Shared {
                file,
                known: Vec::new(),
                unreadable,
            })),
            hwnd: Arc::new(AtomicIsize::new(0)),
        };
        let _ = GLOBAL.set(handle.clone());
        if unreadable {
            let why = "the file exists but could not be read";
            log::note("reading the dock", &why);
            notice::show(format!(
                "Rostod could not read your saved pages and apps ({why}).\n\nThe file has been left as it is, and \
                 what you change now is kept in a file called dock.new beside it."
            ));
        }
        let thread_handle = handle.clone();
        if let Err(why) = std::thread::Builder::new()
            .name("rostod-dock".into())
            .spawn(move || run(thread_handle))
        {
            log::note("starting the dock's window", &why);
            notice::show(format!("Rostod could not start its dock ({why})."));
        }
        Dock { handle }
    }

    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }
}

impl Drop for Dock {
    fn drop(&mut self) {
        self.handle.post(WM_CLOSE);
    }
}

struct State {
    /// Where the dock sat when last drawn: the display chosen in the preferences.
    placed: Option<Place>,
    handle: Handle,
    /// Icons already loaded, by app key (the launcher's under `LAUNCHER`); `None` is one that could not be.
    icons: HashMap<String, Option<Pixels>>,
    /// The docked apps as drawn, in order: the ones in view, when there are more than fit.
    entries: Vec<AppEntry>,
    /// What is at each place in the row.
    slots: Vec<Slot>,
    /// How far the apps are scrolled (any number: the row wraps round), and the page they belong to (a new page
    /// starts unscrolled).
    scroll: isize,
    scroll_page: usize,
    shown: bool,
    /// What is on screen: its layout, the desktop behind the window, where the window is.
    layout: Option<Layout>,
    wall: Option<Bgra>,
    keys: Vec<String>,
    origin: (i32, i32),
    /// Each icon's size relative to rest, and how much it is glowing (1 = the one under the pointer).
    scales: Vec<f32>,
    glows: Vec<f32>,
    /// The pointer in window px while it is over the dock.
    pointer: Option<(f32, f32)>,
    /// The icon a button went down on, to tell a click from a drag across.
    pressed: Option<usize>,
    /// The plate as last painted, kept while only its glow changes and not its shape.
    plate: Option<((i32, i32, i32, i32), Bgra)>,
    /// Whether Windows has been asked to say when the pointer leaves.
    tracking: bool,
    animating: bool,
    last_tick: Instant,
    /// Auto-hide: whether it is on, how far out the dock is (1 shown, 0 hidden), where that is heading, and since
    /// when the pointer has been away from a shown dock.
    /// The label for each place in the row, and those drawn so far (by label).
    labels: Vec<String>,
    label_art: HashMap<String, Bgra>,
    /// The apps sliding in after a scroll: how far there is left to go (1 to 0), and which way they come from.
    scroll_anim: f32,
    scroll_dir: f32,
    /// A scroll arrow being held: which way, and since when.
    repeat: Option<(isize, Instant)>,
    /// The strip of screen reserved for the dock (an app bar): whether it is at the top, how thick, and the
    /// monitor it is on; and what the system was last told (so it is not told again).
    reserved: Option<(bool, i32)>,
    bar: Option<BarSet>,
    bar_registered: bool,
    bar_set_at: Option<Instant>,
    /// The next redraw may reuse the desktop picture behind the dock (a scroll does not change what is behind).
    keep_wall: bool,
    auto_hide: bool,
    reveal: f32,
    reveal_goal: f32,
    away_since: Option<Instant>,
    /// A summoned dock stays out until then, even with the pointer away.
    summon_until: Option<Instant>,
    /// The summon shortcut: what it was last asked to be, the manager that holds it, and whether it took.
    hotkey_text: Option<String>,
    hotkeys: Option<GlobalHotKeyManager>,
    hotkey_reg: Option<HotKey>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn run(handle: Handle) {
    // SAFETY: this is the dock's own thread: it sets up COM for itself, registers and creates its window, and runs that
    // window's message loop. Every pointer handed to Windows below outlives the call that takes it.
    unsafe {
        // The icon cache asks the shell about shortcuts, which needs COM.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let class = w!("RostodDock");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_ACCEPTFILES,
            class,
            w!("Rostod dock"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(module.into()),
            None,
        ) else {
            return;
        };
        let mut icons = HashMap::new();
        icons.insert(LAUNCHER.to_string(), Some(dockpaint::launcher_icon()));
        icons.insert(MENU_BUTTON.to_string(), Some(dockpaint::menu_icon()));
        icons.insert("\0prev".to_string(), Some(dockpaint::arrow_icon(true)));
        icons.insert("\0next".to_string(), Some(dockpaint::arrow_icon(false)));
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                placed: None,
                handle: handle.clone(),
                icons,
                entries: Vec::new(),
                slots: Vec::new(),
                scroll: 0,
                scroll_page: 0,
                shown: false,
                layout: None,
                wall: None,
                keys: Vec::new(),
                origin: (0, 0),
                scales: Vec::new(),
                glows: Vec::new(),
                pointer: None,
                pressed: None,
                plate: None,
                tracking: false,
                animating: false,
                last_tick: Instant::now(),
                labels: Vec::new(),
                label_art: HashMap::new(),
                scroll_anim: 0.0,
                scroll_dir: 1.0,
                repeat: None,
                reserved: None,
                bar: None,
                bar_registered: false,
                bar_set_at: None,
                keep_wall: false,
                auto_hide: false,
                reveal: 1.0,
                reveal_goal: 1.0,
                away_since: None,
                summon_until: None,
                hotkey_text: None,
                hotkeys: None,
                hotkey_reg: None,
            })
        });
        handle.hwnd.store(hwnd.0 as isize, Ordering::Release);

        // The Start menu's shortcuts are quick to read. Store apps take a while, so they join in when found.
        let shortcuts = apps::build_index();
        let mut fingerprint = apps::shortcut_roots_fingerprint();
        let mut shortcut_keys: HashSet<String> = shortcuts.iter().map(|e| e.key.clone()).collect();
        if let Ok(mut shared) = handle.shared.lock() {
            shared.known = shortcuts;
        }
        // Keeps the list of apps true to what is installed. The Start menu's folders are watched, so a change is
        // heard as it happens and nothing runs while there is none; they are also looked at once a minute, in case
        // the system missed one. The Store apps, which are slow to find and have no folder to watch, are read
        // again every few minutes.
        let (heard, changes) = std::sync::mpsc::channel::<()>();
        let notify = heard.clone();
        watch::directories(apps::shortcut_roots(), move || {
            let _ = notify.send(());
        });
        let later = handle.clone();
        std::thread::spawn(move || {
            // Held so the channel stays open even if no folder could be watched.
            let _open = heard;
            let mut store_keys: HashSet<String> = HashSet::new();
            let mut next_store = Instant::now();
            loop {
                let mut changed = false;
                let now = apps::shortcut_roots_fingerprint();
                let fresh_shortcuts = (now != fingerprint).then(|| {
                    fingerprint = now;
                    apps::build_index()
                });
                let fresh_store = (Instant::now() >= next_store).then(|| {
                    let list = apps::store_apps();
                    next_store = Instant::now() + STORE_EVERY;
                    list
                });
                if fresh_shortcuts.is_some() || fresh_store.is_some() {
                    if let Ok(mut shared) = later.shared.lock() {
                        if let Some(list) = fresh_shortcuts {
                            replace_source(&mut shared.known, &mut shortcut_keys, list);
                            changed = true;
                        }
                        if let Some(list) = fresh_store {
                            replace_source(&mut shared.known, &mut store_keys, list);
                            changed = true;
                        }
                    }
                }
                if changed {
                    later.poke();
                }
                let wait = next_store
                    .saturating_duration_since(Instant::now())
                    .min(SAFETY_POLL);
                if changes.recv_timeout(wait).is_ok() {
                    // An install writes many files: wait until it has been quiet for a moment.
                    while changes.recv_timeout(SETTLE).is_ok() {}
                }
            }
        });
        // The summon shortcut's presses come to the window as a message of its own.
        let target = hwnd.0 as isize;
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state() == HotKeyState::Pressed {
                let _ = PostMessageW(
                    Some(HWND(target as *mut _)),
                    WM_SUMMON,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }));
        // Draw as soon as the window is up.
        let _ = PostMessageW(Some(hwnd), WM_SPEC, WPARAM(0), LPARAM(0));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// The signed 16-bit halves of a mouse message's `lparam`: client px.
fn client_xy(lparam: LPARAM) -> (i32, i32) {
    (
        (lparam.0 & 0xFFFF) as i16 as i32,
        ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    )
}

/// An app entry for a file (a program, a shortcut, a document, a folder) dropped on the dock: keyed by its path
/// like a Start Menu shortcut, and named for the file.
fn entry_for_path(path: std::path::PathBuf) -> Option<AppEntry> {
    let name = path.file_stem()?.to_string_lossy().to_string();
    if name.is_empty() || !path.exists() {
        return None;
    }
    Some(AppEntry {
        name_lower: name.to_lowercase(),
        name,
        key: path.to_string_lossy().to_string(),
        folder: None,
        target: Target::Shortcut(path),
    })
}

/// The item (0 the launcher, then the docked apps) at client (`x`, `y`), if any.
fn item_at(x: i32, y: i32) -> Option<usize> {
    STATE.with(|s| {
        let s = s.borrow();
        let state = s.as_ref()?;
        let layout = state.layout.as_ref()?;
        // a dock that is hidden, or on its way, is not there to click
        if state.reveal < 0.95 {
            return None;
        }
        layout
            .frame(&state.scales)
            .icon_at(layout, (x as f32, y as f32))
    })
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_SPEC => {
            redraw(hwnd);
            SetTimer(Some(hwnd), REFRESH_TIMER, REFRESH_MS, None);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            redraw(hwnd);
            LRESULT(0)
        }
        WM_FRESH_ICONS => {
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    state.icons.clear();
                }
            });
            redraw(hwnd);
            LRESULT(0)
        }
        WM_SUMMON => {
            summon(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == REFRESH_TIMER => {
            redraw(hwnd);
            LRESULT(0)
        }
        // Files dropped on the dock go onto the page being shown.
        WM_DROPFILES => {
            let drop = HDROP(wparam.0 as *mut _);
            let count = DragQueryFileW(drop, u32::MAX, None);
            let handle = STATE.with(|s| s.borrow().as_ref().map(|st| st.handle.clone()));
            for i in 0..count {
                let len = DragQueryFileW(drop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let got = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                let path = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..got]));
                if let (Some(handle), Some(entry)) = (&handle, entry_for_path(path)) {
                    handle.add(&entry);
                }
            }
            DragFinish(drop);
            LRESULT(0)
        }
        // Another bar came, went or moved: place ours again (the shell's own echo of our doing so is ignored).
        WM_APPBAR => {
            if wparam.0 as u32 == ABN_POSCHANGED {
                let ours = STATE.with(|s| {
                    s.borrow().as_ref().is_some_and(|st| {
                        st.bar_set_at
                            .is_some_and(|at| at.elapsed().as_millis() < 700)
                    })
                });
                if !ours {
                    STATE.with(|s| {
                        if let Some(st) = s.borrow_mut().as_mut() {
                            st.bar = None;
                        }
                    });
                    redraw(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == REPEAT_TIMER => {
            repeat_tick(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == AUTO_TIMER => {
            auto_poll(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == ANIM_TIMER => {
            tick(hwnd);
            LRESULT(0)
        }
        // The wheel scrolls the apps along when there are more than fit: up goes left.
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) as u16 as i16) as isize / 120;
            let paged = STATE.with(|s| {
                s.borrow()
                    .as_ref()
                    .is_some_and(|st| st.slots.iter().any(|x| matches!(x, Slot::Prev)))
            });
            if paged && notches != 0 {
                scroll_by(hwnd, -notches * SCROLL_WHEEL, true);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            hover(hwnd, Some(client_xy(lparam)));
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    state.tracking = false;
                    state.pressed = None;
                }
            });
            hover(hwnd, None);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            // the dock never takes the keyboard, so a menu or box open over it would not notice this click
            dockmenu::close();
            dockinput::close();
            dockprefs::close();
            dockabout::close();
            let (x, y) = client_xy(lparam);
            let item = item_at(x, y);
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    state.pressed = item;
                }
            });
            // A scroll arrow acts as soon as it is pressed, and goes on scrolling for as long as it is held.
            let dir = match item.and_then(slot_at) {
                Some(Slot::Prev) => -1,
                Some(Slot::Next) => 1,
                _ => 0,
            };
            if dir != 0 {
                scroll_by(hwnd, dir * page_of_icons(), true);
                STATE.with(|s| {
                    if let Some(state) = s.borrow_mut().as_mut() {
                        state.repeat = Some((dir, Instant::now()));
                    }
                });
                SetTimer(Some(hwnd), REPEAT_TIMER, REPEAT_MS, None);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            stop_repeat(hwnd);
            let (x, y) = client_xy(lparam);
            let item = item_at(x, y);
            let pressed = STATE.with(|s| s.borrow_mut().as_mut().and_then(|st| st.pressed.take()));
            // a click is a press and a release on the same icon
            if let (Some(down), Some(up)) = (pressed, item) {
                if down == up {
                    activate(up);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = client_xy(lparam);
            if let Some(item) = item_at(x, y) {
                match slot_at(item) {
                    Some(Slot::Menu) => dock_menu(),
                    Some(Slot::App(_)) => app_menu(item),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        // Clicking the dock must not take the keyboard from whatever has it.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => {
            let _ = KillTimer(Some(hwnd), REFRESH_TIMER);
            let _ = KillTimer(Some(hwnd), ANIM_TIMER);
            let _ = KillTimer(Some(hwnd), AUTO_TIMER);
            let _ = KillTimer(Some(hwnd), REPEAT_TIMER);
            sync_appbar(hwnd, None);
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            // The window is going: nobody may post to this handle any more, since it could be reused.
            if let Some(handle) = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|s| s.as_ref().map(|st| st.handle.clone()))
            }) {
                handle.hwnd.store(0, Ordering::Release);
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// Menu ids for the launcher's menu; a page's is `PAGE_BASE` and its place.
const PAGE_BASE: u32 = 100;
const NEW_PAGE: u32 = 1;
const DELETE_PAGE: u32 = 2;
const REMOVE_APP: u32 = 1;

/// Say so, in the log and to the user, if something they asked for could not be done.
fn report(what: &str, result: Result<(), context::ShellError>) {
    if let Err(why) = result {
        log::note(what, &why);
        notice::show(why.to_string());
    }
}

/// A click on item `item`: the launcher opens the page menu, the button the dock's menu, an arrow moves along the
/// apps, and an app starts.
fn activate(item: usize) {
    match slot_at(item) {
        Some(Slot::Launcher) => page_menu(),
        Some(Slot::Menu) => dock_menu(),
        Some(Slot::App(_)) => {
            if let Some(entry) = entry_at(item) {
                report("starting an app", context::launch(&entry));
            }
        }
        _ => {}
    }
}

/// How many icons a notch of the mouse wheel scrolls.
const SCROLL_WHEEL: isize = 3;

/// How far an arrow click scrolls: all but one of the icons in view, so the one at the edge you scrolled from
/// ends up at the opposite edge. That icon is the landmark that shows how far you went.
fn page_of_icons() -> isize {
    let in_view = STATE.with(|s| s.borrow().as_ref().map_or(0, |st| st.entries.len()));
    in_view.saturating_sub(1).max(1) as isize
}

/// Scroll the apps by `delta` icons (positive: left, so later ones come into view). The row wraps round, so
/// there is no end to stop at; `redraw` takes the remainder.
fn scroll_by(hwnd: HWND, delta: isize, animate: bool) {
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            state.scroll += delta;
            state.keep_wall = true;
            if animate {
                state.scroll_anim = 1.0;
                state.scroll_dir = if delta > 0 { 1.0 } else { -1.0 };
            }
        }
    });
    redraw(hwnd);
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        (!state.animating).then(|| {
            state.animating = true;
            state.last_tick = Instant::now();
        })
    });
    if start.is_some() {
        // SAFETY: `hwnd` is the dock's window and this runs on its thread; with no callback the timer posts `WM_TIMER` to it.
        unsafe {
            SetTimer(Some(hwnd), ANIM_TIMER, ANIM_MS, None);
        }
    }
}

/// Reserve a strip of the screen for the dock, or give it back (`None`). `want` is whether it is at the top, how
/// thick it is and the monitor's whole area. The shell moves the work area in by that much, so maximised windows
/// stop short of the dock; it tells the system again only when something changed.
fn sync_appbar(hwnd: HWND, want: Option<(bool, i32, WorkArea)>) {
    let now = STATE.with(|s| s.borrow().as_ref().map(|st| (st.bar, st.bar_registered)));
    let Some((current, registered)) = now else {
        return;
    };
    let mut data = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        ..Default::default()
    };
    let Some((top, thickness, monitor)) = want else {
        if registered {
            // SAFETY: `data` has `cbSize` and `hWnd` set and outlives the call.
            unsafe {
                SHAppBarMessage(ABM_REMOVE, &mut data);
            }
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.bar = None;
                    st.bar_registered = false;
                    st.reserved = None;
                }
            });
        }
        return;
    };
    let rect = (
        monitor.x,
        monitor.y,
        monitor.x + monitor.w,
        monitor.y + monitor.h,
    );
    if registered && current == Some((top, thickness, rect)) {
        return;
    }
    // SAFETY: `data` is initialised as above, names the dock's own window, and outlives the calls.
    unsafe {
        if !registered {
            data.uCallbackMessage = WM_APPBAR;
            if SHAppBarMessage(ABM_NEW, &mut data) == 0 {
                return;
            }
        }
        data.uEdge = if top { ABE_TOP } else { ABE_BOTTOM };
        data.rc = RECT {
            left: rect.0,
            top: if top { rect.1 } else { rect.3 - thickness },
            right: rect.2,
            bottom: if top { rect.1 + thickness } else { rect.3 },
        };
        // the shell moves the rectangle clear of the taskbar and any other bar; the thickness is ours to keep
        SHAppBarMessage(ABM_QUERYPOS, &mut data);
        if top {
            data.rc.bottom = data.rc.top + thickness;
        } else {
            data.rc.top = data.rc.bottom - thickness;
        }
        SHAppBarMessage(ABM_SETPOS, &mut data);
    }
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.bar = Some((top, thickness, rect));
            st.bar_registered = true;
            st.reserved = Some((top, thickness));
            st.bar_set_at = Some(Instant::now());
        }
    });
}

/// The button let go: stop scrolling.
fn stop_repeat(hwnd: HWND) {
    let had = STATE.with(|s| {
        s.borrow_mut()
            .as_mut()
            .is_some_and(|st| st.repeat.take().is_some())
    });
    if had {
        // SAFETY: `hwnd` is the dock's window; killing a timer that is not set is harmless.
        unsafe {
            let _ = KillTimer(Some(hwnd), REPEAT_TIMER);
        }
    }
}

/// While a scroll arrow is held: after a moment, an icon at a time until the button comes up (which may be
/// somewhere else than over the dock, so the button itself is asked).
fn repeat_tick(hwnd: HWND) {
    // SAFETY: `GetAsyncKeyState` takes a virtual-key code and no pointers.
    let held = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
    let step = STATE.with(|s| {
        let s = s.borrow();
        s.as_ref()
            .and_then(|st| st.repeat)
            .filter(|(_, since)| since.elapsed().as_millis() >= HOLD_DELAY_MS)
            .map(|(dir, _)| dir)
    });
    if !held {
        stop_repeat(hwnd);
    } else if let Some(dir) = step {
        scroll_by(hwnd, dir, false);
    }
}

/// What a menu for item `item` needs: where to rise from, the scale, the work area and the dock's handle.
fn menu_context(item: usize) -> Option<(Anchor, f32, WorkArea, Handle)> {
    STATE.with(|s| {
        let s = s.borrow();
        let state = s.as_ref()?;
        let layout = state.layout.as_ref()?;
        let place = state.placed?;
        let spot = *layout.frame(&state.scales).icons.get(item)?;
        // centred on the icon, a little clear of it: above it for a dock at the bottom, below it at the top
        let gap = 6.0 * layout.scale;
        let x = state.origin.0 + (spot.x + spot.size / 2.0) as i32;
        let anchor = if layout.flip {
            Anchor {
                at: (
                    x,
                    state.origin.1 + (layout.plate_y + layout.plate_h + gap) as i32,
                ),
                below: true,
            }
        } else {
            Anchor {
                at: (x, state.origin.1 + (spot.foot - spot.size - gap) as i32),
                below: false,
            }
        };
        Some((anchor, place.scale, place.work, state.handle.clone()))
    })
}

/// The launcher's menu: the pages, with the shown one checked. Making and deleting them is in the dock menu.
fn page_menu() {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Launcher)) else {
        return;
    };
    let (names, current) = handle.pages();
    let items: Vec<Item> = names
        .iter()
        .enumerate()
        .map(|(i, name)| Item::new(PAGE_BASE + i as u32, name.clone()).checked(i == current))
        .collect();
    dockmenu::show(dockmenu::Request {
        items,
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| {
            if id >= PAGE_BASE {
                handle.switch_to((id - PAGE_BASE) as usize);
            }
        }),
    });
}

const ADD_APP: u32 = 3;
const RENAME_PAGE: u32 = 4;
const PREFERENCES: u32 = 5;
const ABOUT: u32 = 7;
const APP_BASE: u32 = 1000;
/// Most apps shown in one menu; more go on to a "More" row, since a menu does not scroll.
const PER_MENU: usize = 22;

/// The menu button's menu (and the dock's, by right-click): add an app, make or delete a page.
fn dock_menu() {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    // the first page, Dock, can be neither renamed nor deleted
    let (_, current) = handle.pages();
    dockmenu::show(dockmenu::Request {
        items: vec![
            Item::new(ADD_APP, "Add app\u{2026}"),
            Item::separator(),
            Item::new(NEW_PAGE, "New page"),
            Item::new(RENAME_PAGE, "Rename page\u{2026}").enabled(current > 0),
            Item::new(DELETE_PAGE, "Delete this page").enabled(current > 0),
            Item::separator(),
            Item::new(PREFERENCES, "Preferences\u{2026}"),
            Item::new(ABOUT, "About Rostod\u{2026}"),
        ],
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| match id {
            ADD_APP => letter_menu(),
            NEW_PAGE => handle.new_page(),
            RENAME_PAGE => rename_page(),
            DELETE_PAGE => handle.delete_current_page(),
            PREFERENCES => preferences(),
            ABOUT => about_menu(),
            _ => {}
        }),
    });
}

/// About Rostod: the tabbed dialog, centred on the screen the dock is on.
fn about_menu() {
    let Some((_, scale, work, _)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    dockabout::show(dockabout::Request { scale, work });
}

/// Make the summon shortcut `text` (empty for none), if it is not already.
fn sync_hotkey(state: &mut State, text: &str) {
    if state.hotkey_text.as_deref() == Some(text) {
        return;
    }
    state.hotkey_text = Some(text.to_string());
    if let (Some(manager), Some(old)) = (state.hotkeys.as_ref(), state.hotkey_reg.take()) {
        if let Err(why) = manager.unregister(old) {
            log::note("releasing the old summon shortcut", &why);
        }
    }
    if text.is_empty() {
        return;
    }
    if state.hotkeys.is_none() {
        state.hotkeys = match GlobalHotKeyManager::new() {
            Ok(manager) => Some(manager),
            Err(why) => {
                log::note("starting the summon shortcut's manager", &why);
                None
            }
        };
    }
    let (Some(manager), Some(key)) = (
        state.hotkeys.as_ref(),
        crate::hotkey::hotkey_from_text(text),
    ) else {
        return;
    };
    if manager.register(key).is_ok() {
        state.hotkey_reg = Some(key);
    }
}

/// Whether the summon shortcut in the preferences is the one the system is holding for us (true too when there is
/// none, which is not a failure).
pub fn hotkey_ok() -> bool {
    STATE.with(|s| {
        s.borrow().as_ref().is_none_or(|state| {
            state.hotkey_text.as_deref() == Some("") || state.hotkey_reg.is_some()
        })
    })
}

/// The shortcut was pressed: bring the dock out if it is hidden, and open its page menu.
fn summon(hwnd: HWND) {
    let wake = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        state.summon_until = Some(Instant::now() + std::time::Duration::from_millis(SUMMON_MS));
        state.away_since = None;
        let before = state.reveal_goal;
        state.reveal_goal = 1.0;
        (before != 1.0 && !state.animating).then(|| {
            state.animating = true;
            state.last_tick = Instant::now();
        })
    });
    if wake.is_some() {
        // SAFETY: `hwnd` is the dock's window and this runs on its thread; with no callback the timer posts `WM_TIMER` to it.
        unsafe {
            SetTimer(Some(hwnd), ANIM_TIMER, ANIM_MS, None);
        }
    }
    page_menu();
}

/// Open the preferences box. Its changes are applied as they are made.
fn preferences() {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    dockprefs::show(dockprefs::Request {
        prefs: handle.prefs(),
        scale,
        anchor,
        work,
        on_change: Box::new(move |prefs| {
            // the shortcut is made now, so the box can say at once whether it took
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    sync_hotkey(state, &prefs.hotkey);
                }
            });
            handle.set_prefs(prefs);
        }),
    });
}

/// Ask for the shown page's new name.
fn rename_page() {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    let (names, current) = handle.pages();
    dockinput::show(dockinput::Request {
        title: "Rename page".to_string(),
        initial: names.get(current).cloned().unwrap_or_default(),
        max: list_file::MAX_NAME,
        scale,
        anchor,
        work,
        on_done: Box::new(move |name| handle.rename_current_page(&name)),
    });
}

/// The letter an app is filed under: its first letter or digit, upper case; digits and the rest under `#`.
fn letter_of(name: &str) -> char {
    name.chars().find(|c| c.is_alphanumeric()).map_or('#', |c| {
        let c = c.to_uppercase().next().unwrap_or(c);
        if c.is_alphabetic() {
            c
        } else {
            '#'
        }
    })
}

/// Step one of adding an app: the letters that have apps.
fn letter_menu() {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    let mut letters: Vec<char> = handle
        .catalogue()
        .iter()
        .map(|e| letter_of(&e.name))
        .collect();
    letters.sort_unstable();
    letters.dedup();
    if letters.is_empty() {
        return;
    }
    // a menu is one column, so more than a screenful of letters would not fit: show them as ranges
    let items: Vec<Item> = letters
        .iter()
        .map(|&c| Item::new(c as u32, c.to_string()))
        .collect();
    dockmenu::show(dockmenu::Request {
        items,
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| {
            if let Some(c) = char::from_u32(id) {
                app_menu_for(c, 0);
            }
        }),
    });
}

/// Step two: the apps under `letter`, `from` the n-th, with a tick on those already on this page.
fn app_menu_for(letter: char, from: usize) {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    let apps: Vec<AppEntry> = handle
        .catalogue()
        .into_iter()
        .filter(|e| letter_of(&e.name) == letter)
        .collect();
    let rest = apps.len().saturating_sub(from + PER_MENU);
    let shown: Vec<AppEntry> = apps.iter().skip(from).take(PER_MENU).cloned().collect();
    let mut items: Vec<Item> = shown
        .iter()
        .enumerate()
        .map(|(i, e)| {
            Item::new(APP_BASE + i as u32, e.name.clone())
                .checked(handle.docked(&e.key))
                .icon(icons::pixels(e).map(std::sync::Arc::new))
        })
        .collect();
    if rest > 0 {
        items.push(Item::separator());
        items.push(Item::new(1, format!("More ({rest})\u{2026}")));
    }
    dockmenu::show(dockmenu::Request {
        items,
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| {
            if id == 1 {
                app_menu_for(letter, from + PER_MENU);
            } else if let Some(entry) = shown.get(id.wrapping_sub(APP_BASE) as usize) {
                handle.add(entry);
            }
        }),
    });
}

const COPY_APP: u32 = 2;
const MOVE_APP: u32 = 3;
const RUN_ADMIN: u32 = 4;
const OPEN_LOCATION: u32 = 5;

/// The right-click menu of a docked app: take it off the page, or send it to another.
fn app_menu(item: usize) {
    let Some((anchor, scale, work, handle)) = menu_context(item) else {
        return;
    };
    let Some(entry) = entry_at(item) else {
        return;
    };
    let (names, current) = handle.pages();
    let others = names.len() > 1;
    let mut items = vec![
        Item::new(MOVE_APP, "Move to page\u{2026}").enabled(others),
        Item::new(COPY_APP, "Copy to page\u{2026}").enabled(others),
        Item::separator(),
        Item::new(REMOVE_APP, "Remove from this page"),
        Item::separator(),
    ];
    // a shortcut can be run elevated and shown in its folder; a Store app cannot
    if matches!(entry.target, Target::Shortcut(_)) {
        items.push(Item::new(RUN_ADMIN, "Run as administrator"));
        items.push(Item::new(OPEN_LOCATION, "Open file location"));
    }
    dockmenu::show(dockmenu::Request {
        items,
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| match id {
            REMOVE_APP => handle.remove(&entry.key),
            RUN_ADMIN => report(
                "starting an app as administrator",
                context::run_as_admin(&entry),
            ),
            OPEN_LOCATION => report("opening an app's folder", context::open_location(&entry)),
            MOVE_APP => page_picker(entry, names, current, Transfer::Move),
            COPY_APP => page_picker(entry, names, current, Transfer::Copy),
            _ => {}
        }),
    });
}

/// Step two of moving or copying an app: which page.
fn page_picker(entry: AppEntry, names: Vec<String>, current: usize, how: Transfer) {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    let items: Vec<Item> = names
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != current)
        .map(|(i, name)| Item::new(PAGE_BASE + i as u32, name.clone()))
        .collect();
    dockmenu::show(dockmenu::Request {
        items,
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| {
            if id >= PAGE_BASE {
                handle.send_to(&entry.key, (id - PAGE_BASE) as usize, how);
            }
        }),
    });
}

/// Lay the dock out again: resolve the docked list, load the icons and capture the wallpaper behind the window.
/// Then show it.
fn redraw(hwnd: HWND) {
    let Some((place, entries, slots, prefs)) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        // The docked keys that can be resolved to an app, in order; one that cannot (a Store app not found
        // yet, an app since uninstalled) stays in the list but is left out of the picture.
        let (all, page, prefs, page_name): (Vec<AppEntry>, usize, Prefs, String) = state
            .handle
            .shared
            .lock()
            .map(|shared| {
                (
                    shared
                        .file
                        .current_page()
                        .apps
                        .iter()
                        .filter_map(|key| shared.known.iter().find(|e| e.key == *key).cloned())
                        .collect(),
                    shared.file.current,
                    shared.file.prefs.clone(),
                    shared.file.current_page().name.clone(),
                )
            })
            .unwrap_or_default();

        sync_hotkey(state, &prefs.hotkey);
        // the display the preferences name; the one the app sent only if none can be found
        let all_monitors = monitors::list();
        let place = monitors::resolve(&all_monitors, &prefs.monitor).map(|m| Place {
            work: m.work,
            scale: m.scale,
        })?;
        state.placed = Some(place);

        // The dock is never wider than the screen. If every app fits it is one row. If not, the dock is as wide
        // as it can be, with the apps scrolled along it by an arrow at each end (or the mouse wheel).
        let scale = place.scale;
        let avail = ((place.work.w as f32 * prefs.width as f32 / 100.0) as i32)
            .min(place.work.w - (2.0 * SIDE_MARGIN * scale) as i32);
        let (slots, entries) = if all.len() <= Layout::capacity(2, scale, avail, Some(0)) {
            state.scroll = 0;
            let mut slots = vec![Slot::Launcher, Slot::Menu];
            slots.extend((0..all.len()).map(Slot::App));
            (slots, all)
        } else {
            let in_view = Layout::capacity(4, scale, avail, Some(1));
            if state.scroll_page != page {
                state.scroll = 0;
            }
            // the apps are a ring: scrolled past the last, the first comes round again
            let first = state.scroll.rem_euclid(all.len() as isize) as usize;
            state.scroll = first as isize;
            let shown: Vec<AppEntry> = (0..in_view)
                .map(|i| all[(first + i) % all.len()].clone())
                .collect();
            let mut slots = vec![Slot::Prev, Slot::Launcher, Slot::Menu];
            slots.extend((0..shown.len()).map(Slot::App));
            slots.push(Slot::Next);
            (slots, shown)
        };
        state.scroll_page = page;
        for entry in &entries {
            state
                .icons
                .entry(entry.key.clone())
                .or_insert_with(|| icons::pixels(entry));
        }
        state.entries = entries.clone();
        state.slots = slots.clone();
        // what each place is called when the pointer rests on it
        let font = text::Font::ui((13.0 * scale).round() as i32);
        state.labels = slots
            .iter()
            .map(|slot| match slot {
                Slot::Prev => "Scroll left".to_string(),
                Slot::Next => "Scroll right".to_string(),
                Slot::Launcher => page_name.clone(),
                Slot::Menu => "Dock menu".to_string(),
                Slot::App(i) => entries.get(*i).map(|e| e.name.clone()).unwrap_or_default(),
            })
            .collect();
        for label in state.labels.clone() {
            if !label.is_empty() && !state.label_art.contains_key(&label) {
                if let Some(art) = text::render(&label, font, (255, 255, 255)) {
                    state.label_art.insert(label, art);
                }
            }
        }
        Some((place, entries, slots, prefs))
    }) else {
        return;
    };

    let started = Instant::now();
    // the divider follows the launcher, wherever it is
    let divider_after = slots.iter().position(|&s| s == Slot::Launcher);
    let top = prefs.edge == Edge::Top;
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            if state.auto_hide != prefs.auto_hide {
                state.auto_hide = prefs.auto_hide;
                state.away_since = None;
                if prefs.auto_hide {
                    // SAFETY: `hwnd` is the dock's window and this runs on its thread; with no callback the timer posts `WM_TIMER` to it.
                    unsafe {
                        SetTimer(Some(hwnd), AUTO_TIMER, AUTO_MS, None);
                    }
                } else {
                    // SAFETY: `hwnd` is the dock's window; killing a timer that is not set is harmless.
                    unsafe {
                        let _ = KillTimer(Some(hwnd), AUTO_TIMER);
                    }
                    // always out again
                    state.reveal_goal = 1.0;
                    state.reveal = 1.0;
                }
            }
        }
    });
    let layout = Layout::with_divider(slots.len(), place.scale, divider_after).flipped(top);
    let margin = (MARGIN * layout.scale).round() as i32;
    // The strip of screen the dock takes from other windows, if it is to: from the window's far edge in to the
    // plate, and the margin round it.
    let thickness = if top {
        layout.plate_y + layout.plate_h + (BOTTOM * layout.scale) + margin as f32
    } else {
        layout.h as f32 - layout.plate_y + margin as f32
    }
    .ceil() as i32;
    let bounds = monitors::bounds_near(&place.work);
    let want = (prefs.reserve && !prefs.auto_hide)
        .then(|| bounds.map(|(_, monitor)| (top, thickness, monitor)))
        .flatten();
    sync_appbar(hwnd, want);
    // The work area as it is now, with what the dock itself holds back given back, so that reserving room
    // does not push the dock off its own edge.
    let mut work = bounds
        .and_then(|_| monitors::bounds_near(&place.work))
        .map_or(place.work, |(work, _)| work);
    if let Some((reserved_top, held)) =
        STATE.with(|s| s.borrow().as_ref().and_then(|st| st.reserved))
    {
        if reserved_top {
            work.y -= held;
        }
        work.h += held;
    }
    let x = work.x + (work.w - layout.w) / 2;
    let y = if top {
        work.y + margin
    } else {
        work.y + work.h - layout.h - margin
    };
    // what is behind the dock is captured again unless only the icons moved
    let kept = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        let keep = std::mem::take(&mut state.keep_wall);
        let same = state.origin == (x, y)
            && state
                .layout
                .as_ref()
                .is_some_and(|l| (l.w, l.h) == (layout.w, layout.h));
        (keep && same).then(|| state.wall.take()).flatten()
    });
    let wall: Option<Bgra> =
        kept.or_else(|| wallpaper::desktop_region((x, y, x + layout.w, y + layout.h)));
    if std::env::var_os("ROSTOD_DEBUG_DOCK").is_some() {
        eprintln!(
            "dock: capture {:?}, {}x{} px, {} apps{}",
            started.elapsed(),
            layout.w,
            layout.h,
            entries.len(),
            if wall.is_some() {
                ""
            } else {
                " (no wallpaper)"
            }
        );
    }
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            let keys: Vec<String> = slots.iter().map(|s| s.key(&entries)).collect();
            // The same icons in the same places keep their size; a new row starts at rest.
            if state.keys != keys || state.scales.len() != keys.len() {
                state.scales = vec![1.0; keys.len()];
                state.glows = vec![0.0; keys.len()];
                state.pressed = None;
            }
            state.keys = keys;
            state.layout = Some(layout);
            state.wall = wall;
            state.plate = None;
            state.origin = (x, y);
        }
    });
    paint(hwnd);
    // an open preferences box follows the dock when it moves
    if let Some((anchor, _, work, _)) = menu_context(item_of(Slot::Menu)) {
        dockprefs::reanchor(anchor, work);
    }
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            if !state.shown {
                state.shown = true;
                // SAFETY: `hwnd` is the dock's own window, and this runs on its thread.
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
        }
    });
}

/// Compose the plate and the icons at their current sizes and hand the frame to the window.
fn paint(hwnd: HWND) {
    let frame = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        let layout = state.layout.as_ref()?;
        let frame = layout.frame(&state.scales);
        // The glass is made again only when the plate's shape changed, not for a glow alone.
        let key = (
            frame.plate.0.round() as i32,
            frame.plate.1.round() as i32,
            frame.plate.2.round() as i32,
            frame.plate.3.round() as i32,
        );
        if state.plate.as_ref().map(|p| p.0) != Some(key) {
            let plate = dockpaint::render_plate(layout, &frame, state.wall.as_ref())?;
            state.plate = Some((key, plate));
        }
        let plate = &state.plate.as_ref()?.1;
        let icons: Vec<Option<&Pixels>> = state
            .keys
            .iter()
            .map(|key| state.icons.get(key).and_then(|icon| icon.as_ref()))
            .collect();
        // Just after a scroll the apps slide in from the side they were scrolled toward, fading up, and only
        // show between the arrows.
        let mut frame = frame;
        let mut fades = vec![1.0f32; frame.icons.len()];
        let mut clip = (0, i32::MAX);
        if state.scroll_anim > 0.0 {
            let t = state.scroll_anim;
            let ease = t * t;
            let dist = layout.icon * 1.6 * ease * state.scroll_dir;
            let apps: Vec<usize> = state
                .slots
                .iter()
                .enumerate()
                .filter(|(_, s)| matches!(s, Slot::App(_)))
                .map(|(i, _)| i)
                .collect();
            for &i in &apps {
                if let Some(spot) = frame.icons.get_mut(i) {
                    spot.x += dist;
                }
                fades[i] = 1.0 - ease;
            }
            if let (Some(&first), Some(&last)) = (apps.first(), apps.last()) {
                let (left, right) = (
                    frame.icons[first.saturating_sub(1)],
                    frame.icons.get(last + 1),
                );
                clip = (
                    (left.x + left.size + layout.gap / 2.0) as i32,
                    right.map_or(i32::MAX, |r| (r.x - layout.gap / 2.0) as i32),
                );
            }
        }
        let mut image =
            dockpaint::compose_with(layout, &frame, plate, &icons, &state.glows, &fades, clip);
        let labels: Vec<Option<&Bgra>> = state
            .labels
            .iter()
            .map(|l| state.label_art.get(l))
            .collect();
        dockpaint::draw_labels(&mut image, layout, &frame, &labels, &state.glows);
        if state.reveal < 0.999 {
            image = dockpaint::hiding(&image, layout, state.reveal);
        }
        Some((image, state.origin))
    });
    if let Some((image, at)) = frame {
        present(hwnd, &image, at);
    }
}

/// The pointer moved over the window, or left it (`None`): remember where, and wake the animation.
fn hover(hwnd: HWND, at: Option<(i32, i32)>) {
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        if at.is_some() && !state.tracking {
            state.tracking = true;
            // SAFETY: the `TRACKMOUSEEVENT` is fully set (size, flags, window) and lives through the call.
            unsafe {
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
            }
        }
        state.pointer = at.map(|(x, y)| (x as f32, y as f32));
        (!state.animating).then(|| {
            state.animating = true;
            state.last_tick = Instant::now();
        })
    });
    if start.is_some() {
        // SAFETY: `hwnd` is the dock's window and this runs on its thread; with no callback the timer posts `WM_TIMER` to it.
        unsafe {
            SetTimer(Some(hwnd), ANIM_TIMER, ANIM_MS, None);
        }
    }
}

/// `v` moved toward `goal` by the share `k` of the way, snapping once it is close.
fn approach(v: f32, goal: f32, k: f32) -> f32 {
    let next = v + (goal - v) * k;
    if (goal - next).abs() < 0.002 {
        goal
    } else {
        next
    }
}

/// While auto-hide is on: look at where the pointer is. It brings the dock out when it reaches the handle at the
/// screen's edge, and sends it away once it has been away from the dock a moment, with nothing open from it and
/// no button held. (The pointer is read directly: a hidden dock has nothing under it to send mouse messages.)
fn auto_poll(hwnd: HWND) {
    let wake = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        if !state.auto_hide {
            return None;
        }
        let layout = state.layout.as_ref()?;
        let mut at = POINT::default();
        // SAFETY: `at` is a valid `POINT` for `GetCursorPos` to write into.
        unsafe { GetCursorPos(&mut at).ok()? };
        let (x, y) = (
            (at.x - state.origin.0) as f32,
            (at.y - state.origin.1) as f32,
        );
        let sc = layout.scale;
        let h = layout.h as f32;
        let (hx, _, hw, _) = dockpaint::handle_rect(layout);
        // the handle's zone: a strip along the screen's edge, a little wider than the handle itself
        let near_edge = if layout.flip {
            y <= 26.0 * sc && y >= -60.0 * sc
        } else {
            y >= h - 26.0 * sc && y <= h + 60.0 * sc
        };
        let in_handle = near_edge && x >= hx - 80.0 * sc && x <= hx + hw + 80.0 * sc;
        // the dock's own zone: the plate with room round it
        let frame = layout.frame(&state.scales);
        let (px, _, pw, _) = frame.plate;
        let in_dock = x >= px - 24.0 * sc
            && x <= px + pw + 24.0 * sc
            && if layout.flip {
                y <= layout.plate_y + layout.plate_h + 40.0 * sc && y >= -60.0 * sc
            } else {
                y >= layout.plate_y - 40.0 * sc && y <= h + 60.0 * sc
            };
        let busy = dockmenu::is_open()
            || dockinput::is_open()
            || dockprefs::is_open()
            || dockabout::is_open()
            || state.summon_until.is_some_and(|t| Instant::now() < t)
            // SAFETY: `GetAsyncKeyState` takes a virtual-key code and no pointers.
            || unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
        let before = state.reveal_goal;
        if state.reveal_goal >= 1.0 {
            if in_dock || busy {
                state.away_since = None;
            } else {
                let since = *state.away_since.get_or_insert_with(Instant::now);
                if since.elapsed().as_millis() >= HIDE_DELAY_MS {
                    state.reveal_goal = 0.0;
                    state.away_since = None;
                }
            }
        } else if in_handle || (in_dock && state.reveal > 0.3) {
            state.reveal_goal = 1.0;
            state.away_since = None;
        }
        (state.reveal_goal != before && !state.animating).then(|| {
            state.animating = true;
            state.last_tick = Instant::now();
        })
    });
    if wake.is_some() {
        // SAFETY: `hwnd` is the dock's window and this runs on its thread; with no callback the timer posts `WM_TIMER` to it.
        unsafe {
            SetTimer(Some(hwnd), ANIM_TIMER, ANIM_MS, None);
        }
    }
}

/// One animation step: sizes follow the pointer's magnification, and the icon under it glows and rises. The timer
/// stops once everything has settled.
fn tick(hwnd: HWND) {
    let settled = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(state) = s.as_mut() else { return true };
        let Some(layout) = state.layout.as_ref() else {
            state.animating = false;
            return true;
        };
        let now = Instant::now();
        let dt = now.duration_since(state.last_tick).as_secs_f32().min(0.1);
        state.last_tick = now;
        let (k, kg) = (
            1.0 - (-FOLLOW_RATE * dt).exp(),
            1.0 - (-GLOW_RATE * dt).exp(),
        );

        // Is the pointer on the dock? Judged against the plate as it is now.
        let current = layout.frame(&state.scales);
        let hovered = state.pointer.and_then(|p| current.icon_at(layout, p));
        let on_dock = hovered.is_some()
            || state.pointer.is_some_and(|(x, y)| {
                x >= current.plate.0 && x <= current.plate.0 + current.plate.2 && layout.in_zone(y)
            });
        // Magnification targets come from the resting layout, so they do not feed back on themselves.
        let mut targets = layout.magnification(state.pointer.filter(|_| on_dock).map(|p| p.0));
        // The scroll arrows stay put: they do not grow, rise or glow under the pointer.
        let still = |i: usize| matches!(state.slots.get(i), Some(Slot::Prev | Slot::Next));
        for (i, target) in targets.iter_mut().enumerate() {
            if still(i) {
                *target = 1.0;
            }
        }

        let mut moving = false;
        if state.scroll_anim > 0.0 {
            state.scroll_anim = approach(state.scroll_anim, 0.0, 1.0 - (-SCROLL_RATE * dt).exp());
            moving = true;
        }
        let kr = 1.0 - (-REVEAL_RATE * dt).exp();
        state.reveal = approach(state.reveal, state.reveal_goal, kr);
        moving |= state.reveal != state.reveal_goal;
        for i in 0..state.scales.len() {
            state.scales[i] = approach(state.scales[i], targets[i], k);
            let goal = if hovered == Some(i) && !still(i) {
                1.0
            } else {
                0.0
            };
            state.glows[i] = approach(state.glows[i], goal, kg);
            moving |= state.scales[i] != targets[i] || state.glows[i] != goal;
        }
        if !moving {
            state.animating = false;
        }
        !moving
    });
    paint(hwnd);
    if settled {
        // SAFETY: `hwnd` is the dock's window; killing a timer that is not set is harmless.
        unsafe {
            let _ = KillTimer(Some(hwnd), ANIM_TIMER);
        }
    }
}

/// Hand a premultiplied BGRA bitmap to the layered window, with its top-left at screen (`x`, `y`).
pub(crate) fn present(hwnd: HWND, image: &Bgra, (x, y): (i32, i32)) {
    // `Bgra`'s fields are public, so the pixel count is checked rather than assumed: the copy below trusts it.
    if image.w as usize * image.h as usize * 4 != image.data.len() {
        return;
    }
    // SAFETY: the DIB section is `image.w` x `image.h` x 4 bytes and `image.data` was checked above to be that long, so the
    // copy stays inside both. Every GDI object made here is released before the block ends.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: image.w as i32,
                biHeight: -(image.h as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        if let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bits.is_null() {
                std::ptr::copy_nonoverlapping(
                    image.data.as_ptr(),
                    bits as *mut u8,
                    image.data.len(),
                );
                let old = SelectObject(dc, bitmap.into());
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    hwnd,
                    Some(screen),
                    Some(&POINT { x, y }),
                    Some(&SIZE {
                        cx: image.w as i32,
                        cy: image.h as i32,
                    }),
                    Some(dc),
                    Some(&POINT { x: 0, y: 0 }),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                SelectObject(dc, old);
            }
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(key: &str) -> AppEntry {
        AppEntry {
            name: key.to_string(),
            name_lower: key.to_string(),
            key: key.to_string(),
            folder: None,
            target: Target::Aumid(key.to_string()),
        }
    }

    #[test]
    fn a_source_re_read_replaces_only_its_own_apps() {
        let mut known = vec![app("old"), app("kept"), app("dropped")];
        let mut keys: HashSet<String> = ["old".to_string(), "kept".to_string()].into();
        replace_source(&mut known, &mut keys, vec![app("kept"), app("new")]);
        let names: Vec<&str> = known.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(
            names,
            ["dropped", "kept", "new"],
            "`old` went, a dropped app stayed"
        );
        assert!(keys.contains("new") && !keys.contains("old"));
        // an app another source already has is not listed twice
        let mut other: HashSet<String> = HashSet::new();
        replace_source(&mut known, &mut other, vec![app("new"), app("extra")]);
        assert_eq!(known.iter().filter(|e| e.key == "new").count(), 1);
        assert!(known.iter().any(|e| e.key == "extra"));
    }

    #[test]
    fn a_save_says_when_it_fails_and_leaves_no_half_file() {
        let dir = std::env::temp_dir().join(format!("rostod-save-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = DockFile::default();

        // `unreadable` keeps the test out of the backup folder, which is the profile's.
        let ok = dir.join("dock");
        write_file(&ok, &file, true).expect("a folder that can be made");
        assert!(ok.is_file() && !ok.with_extension("tmp").exists());

        // a file where the folder should be: the save cannot happen, and says so
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, b"x").unwrap();
        assert!(write_file(&blocker.join("dock"), &file, true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_dock_file_is_never_the_save_target() {
        let real = save_path(false).expect("a profile folder");
        let spare = save_path(true).expect("a profile folder");
        assert_eq!(real.file_name().unwrap(), "dock");
        assert_eq!(spare.file_name().unwrap(), "dock.new");
        assert_eq!(real.parent(), spare.parent());
    }

    #[test]
    fn a_dropped_file_becomes_an_app_keyed_by_its_path() {
        let dir = std::env::temp_dir().join("rostod-drop-test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("My Tool.exe");
        std::fs::write(&file, b"").unwrap();
        let entry = entry_for_path(file.clone()).expect("a file that exists");
        assert_eq!(entry.name, "My Tool");
        assert_eq!(entry.name_lower, "my tool");
        assert_eq!(entry.key, file.to_string_lossy());
        assert!(matches!(entry.target, Target::Shortcut(ref p) if *p == file));
        assert!(entry_for_path(dir.join("gone.exe")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
