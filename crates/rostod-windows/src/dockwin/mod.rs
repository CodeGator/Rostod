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
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, Ordering};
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
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_LBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageTimeoutW,
    SetTimer, ShowWindow, TranslateMessage, UpdateLayeredWindow, IDC_ARROW, MA_NOACTIVATE, MSG,
    SMTO_ABORTIFHUNG, SPI_SETDESKWALLPAPER, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP,
    WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_DROPFILES, WM_ENDSESSION,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_QUERYENDSESSION, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_ACCEPTFILES,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use rostod_core::apps::{AppEntry, Target};
use rostod_core::dock::{self as list_file, Dock as DockFile, Edge, Prefs};
use windows::Win32::UI::Shell::{
    DragFinish, DragQueryFileW, SHAppBarMessage, ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_QUERYPOS,
    ABM_REMOVE, ABM_SETPOS, ABN_POSCHANGED, APPBARDATA, HDROP,
};

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::context;
use crate::dockabout;
use crate::dockguide;
use crate::dockinput;
use crate::dockmenu::{self, Anchor, Item};
use crate::dockpaint::{self, Layout, BOTTOM};
use crate::dockprefs;
use crate::dockupdate;
use crate::glass::Bgra;
use crate::icons::{self, Pixels};
use crate::log;
use crate::monitors::{self, WorkArea};
use crate::notice;
use crate::running;
use crate::text;
use crate::wallpaper;

mod appbar;
mod drag;
mod handle;
mod menus;
mod motion;
mod present;
mod shortcut;
mod sources;
mod store;

pub use handle::{global, Dock, Handle, Transfer};
pub(crate) use present::present;
pub use shortcut::hotkey_ok;

use appbar::*;
use drag::Drag;
use menus::*;
use motion::*;
use shortcut::*;

/// `WM_MOUSELEAVE`, which the headers keep in a part of the API the dock has no other use for.
/// What marks a `label_art` key as the page caption's (the same words drawn smaller are another picture).
const CAPTION_KEY: &str = "\u{1}caption:";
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
/// Something was done on the dock: the wait before going back to the first page begins again.
const WM_HOME_LATER: u32 = WM_APP + 6;
/// Goes back to the first page once the dock has been left alone on another one.
const HOME_TIMER: usize = 7;
const HOME_MS: u32 = (rostod_core::dock::RETURN_HOME_SECS * 1000) as u32;
/// How long a summoned dock stays out while the pointer is elsewhere.
const SUMMON_MS: u64 = 5000;
/// The wallpaper may change (a slideshow), so the glass is made again now and then.
const REFRESH_TIMER: usize = 1;
const REFRESH_MS: u32 = 30_000;
/// The wallpaper's files changed (a slideshow moved on, Spotlight changed, a theme was applied).
const WM_WALL_CHANGED: u32 = WM_APP + 5;
/// A burst of wallpaper news is acted on once it has been quiet this long, which is also about how long Windows
/// takes to put the new picture on screen.
const WALL_TIMER: usize = 5;
const WALL_SETTLE_MS: u32 = 600;
/// Drives the hover animation, only while something is moving.
const ANIM_TIMER: usize = 2;
const ANIM_MS: u32 = 16;
/// How often the Start menu is checked for new or removed apps, and after how many checks the Store apps are read again.
/// Looks at where the pointer is while the dock hides itself.
const AUTO_TIMER: usize = 3;
const AUTO_MS: u32 = 80;
/// Holding a scroll arrow: after `HOLD_DELAY_MS` the row scrolls an icon every `REPEAT_MS` until the button is let go.
/// How often the dock looks for which of its apps are running.
const RUNNING_TIMER: usize = 6;
const RUNNING_MS: u32 = 2_000;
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

struct State {
    /// Where the dock sat when last drawn: the display chosen in the preferences.
    placed: Option<Place>,
    handle: Handle,
    /// Icons already loaded, by app key (the launcher's under `LAUNCHER`); `None` is one that could not be.
    icons: HashMap<String, Option<Pixels>>,
    /// Every key docked on any page at the last layout; `None` before the first. An app that was not in it has
    /// just been added, so its icon is drawn again rather than served from either cache.
    docked: Option<std::collections::HashSet<String>>,
    /// The docked apps as drawn, in order: the ones in view, when there are more than fit.
    entries: Vec<AppEntry>,
    /// The keys of the shown apps that have a window open, so they are marked.
    running: std::collections::HashSet<String>,
    /// Apps just started that have no window yet, by key and when: their icons hop until one appears, and a
    /// second click on them is ignored.
    launching: HashMap<String, Instant>,
    /// When the windows were last looked at for a launching app.
    last_scan: Instant,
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
    /// An app pressed on, which becomes a drag if the pointer goes far enough with the button down.
    drag: Option<Drag>,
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
    /// The key in `label_art` of the shown page's name, for the caption under the icons.
    caption: String,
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
    /// The desktop along the whole row the dock can be in, kept for a little while so that a page with more or fewer
    /// apps (a dock of another width) does not ask Windows for the picture behind it again.
    band: Option<WallBand>,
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
        // Dragging an app out of the dock to the desktop is an OLE drag, which needs OLE on this thread.
        let _ = OleInitialize(None);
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
                docked: None,
                entries: Vec::new(),
                running: Default::default(),
                launching: HashMap::new(),
                last_scan: Instant::now(),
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
                drag: None,
                plate: None,
                tracking: false,
                animating: false,
                last_tick: Instant::now(),
                labels: Vec::new(),
                label_art: HashMap::new(),
                caption: String::new(),
                scroll_anim: 0.0,
                scroll_dir: 1.0,
                repeat: None,
                reserved: None,
                bar: None,
                bar_registered: false,
                bar_set_at: None,
                keep_wall: false,
                band: None,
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

        sources::start(&handle);
        watch_wallpaper(&handle);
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
        // The page shown when Rostod was last closed may not be the first.
        handle.home_later();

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
            SetTimer(Some(hwnd), RUNNING_TIMER, RUNNING_MS, None);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == RUNNING_TIMER => {
            let changed = STATE.with(|s| {
                let mut s = s.borrow_mut();
                let state = s.as_mut()?;
                let now = running::running_keys(&running::scan(), &state.entries);
                (now != state.running).then(|| state.running = now)
            });
            if changed.is_some() {
                paint(hwnd);
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            forget_band();
            redraw(hwnd);
            LRESULT(0)
        }
        // A new desktop picture: what the glass bends is not what is behind the dock any more.
        WM_SETTINGCHANGE if wparam.0 == SPI_SETDESKWALLPAPER.0 as usize => {
            SetTimer(Some(hwnd), WALL_TIMER, WALL_SETTLE_MS, None);
            LRESULT(0)
        }
        WM_WALL_CHANGED => {
            // Each report restarts the wait, so a burst of writes is one redraw.
            SetTimer(Some(hwnd), WALL_TIMER, WALL_SETTLE_MS, None);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == WALL_TIMER => {
            let _ = KillTimer(Some(hwnd), WALL_TIMER);
            forget_band();
            redraw(hwnd);
            LRESULT(0)
        }
        WM_FRESH_ICONS => {
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    // Only the apps' icons are read again. The dock's own buttons, whose keys start with NUL, are
                    // drawn once when the window is made, so dropping them would leave their places blank.
                    state.icons.retain(|key, _| key.starts_with('\0'));
                }
            });
            redraw(hwnd);
            LRESULT(0)
        }
        WM_HOME_LATER => {
            arm_home(hwnd);
            LRESULT(0)
        }
        // While the dock is in use the timer is left to run, so it asks again a minute later: a page must not
        // change under a menu that is about to add to it.
        WM_TIMER if wparam.0 == HOME_TIMER => {
            if !in_use() {
                let _ = KillTimer(Some(hwnd), HOME_TIMER);
                let handle = STATE.with(|s| s.borrow().as_ref().map(|st| st.handle.clone()));
                if let Some(handle) = handle {
                    handle.switch_to(0);
                }
            }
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
            let mut entries = Vec::new();
            for i in 0..count {
                let len = DragQueryFileW(drop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let got = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                let path = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..got]));
                entries.extend(entry_for_path(path));
            }
            DragFinish(drop);
            if let Some(handle) = &handle {
                handle.add_many(&entries);
            }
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
            let at = client_xy(lparam);
            // a drag takes the move itself; otherwise it is only the pointer moving over the dock
            if !drag::moved(hwnd, at) {
                hover(hwnd, Some(at));
            }
            LRESULT(0)
        }
        // Something else took the mouse: a drag that was going is off.
        WM_CAPTURECHANGED => {
            drag::cancel();
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    state.tracking = false;
                    state.pressed = None;
                }
            });
            if !drag::active() {
                hover(hwnd, None);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            // the dock never takes the keyboard, so a menu or box open over it would not notice this click
            dockmenu::close();
            dockinput::close();
            dockprefs::close();
            dockabout::close();
            dockguide::close();
            let (x, y) = client_xy(lparam);
            let item = item_at(x, y);
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    state.pressed = item;
                }
            });
            if let Some(item) = item {
                drag::begin(hwnd, item, (x, y));
            }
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
            // the end of a drag is not a click
            if drag::finish(hwnd) {
                return LRESULT(0);
            }
            let (x, y) = client_xy(lparam);
            let item = item_at(x, y);
            let pressed = STATE.with(|s| s.borrow_mut().as_mut().and_then(|st| st.pressed.take()));
            // a click is a press and a release on the same icon
            if let (Some(down), Some(up)) = (pressed, item) {
                if down == up {
                    activate(hwnd, up);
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
        // The installer (through Windows' Restart Manager) and a shutting-down session ask a program to end this
        // way. Agree to it, and end the whole program, not only the dock: the tray's loop is what keeps it running.
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                crate::tray::quit();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // A closed dock is the end of Rostod (Quit does the same), so the installer's close message ends it too.
            crate::tray::quit();
            let _ = KillTimer(Some(hwnd), REFRESH_TIMER);
            let _ = KillTimer(Some(hwnd), RUNNING_TIMER);
            let _ = KillTimer(Some(hwnd), ANIM_TIMER);
            let _ = KillTimer(Some(hwnd), AUTO_TIMER);
            let _ = KillTimer(Some(hwnd), REPEAT_TIMER);
            let _ = KillTimer(Some(hwnd), WALL_TIMER);
            let _ = KillTimer(Some(hwnd), HOME_TIMER);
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

/// Start the wait before going back to the first page, or drop it if there is nothing to go back from.
fn arm_home(hwnd: HWND) {
    let Some(handle) = STATE.with(|s| s.borrow().as_ref().map(|st| st.handle.clone())) else {
        return;
    };
    let wanted = handle.with_shared(|s| s.file.prefs.return_home && s.file.current != 0);
    // SAFETY: `hwnd` is the dock's window and this runs on its thread; setting a timer that is set restarts it,
    // and killing one that is not is harmless.
    unsafe {
        if wanted {
            SetTimer(Some(hwnd), HOME_TIMER, HOME_MS, None);
        } else {
            let _ = KillTimer(Some(hwnd), HOME_TIMER);
        }
    }
}

/// Whether the pointer is on the dock, something is being dragged, or one of its menus or boxes is up.
fn in_use() -> bool {
    drag::active()
        || dockmenu::is_open()
        || dockinput::is_open()
        || dockprefs::is_open()
        || dockabout::is_open()
        || dockguide::is_open()
        || dockupdate::is_open()
        || STATE.with(|s| s.borrow().as_ref().is_some_and(|st| st.pointer.is_some()))
}

/// Lay the dock out again: resolve the docked list, load the icons and capture the wallpaper behind the window.
/// Then show it.
fn redraw(hwnd: HWND) {
    let Some((place, entries, slots, prefs)) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        // The docked keys that can be resolved to an app, in order; one that cannot (a Store app not found
        // yet, an app since uninstalled) stays in the list but is left out of the picture.
        let (all, page, prefs, page_name, docked): (
            Vec<AppEntry>,
            usize,
            Prefs,
            String,
            std::collections::HashSet<String>,
        ) = state.handle.with_shared(|shared| {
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
                shared
                    .file
                    .pages
                    .iter()
                    .flat_map(|page| page.apps.iter().cloned())
                    .collect(),
            )
        });

        // An app newly added to the dock gets its icon drawn again, so a changed icon shows at once.
        if let Some(before) = &state.docked {
            for key in docked.difference(before) {
                state.icons.remove(key);
                icons::forget(key);
            }
        }
        state.docked = Some(docked);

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
        state.running = running::running_keys(&running::scan(), &entries);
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
        // the page's name under the icons, smaller
        let caption = text::Font::ui((10.5 * scale).round() as i32);
        state.caption = format!("{CAPTION_KEY}{page_name}");
        if !page_name.is_empty() && !state.label_art.contains_key(&state.caption) {
            if let Some(art) = text::render(&page_name, caption, (255, 255, 255)) {
                let key = state.caption.clone();
                state.label_art.insert(key, art);
            }
        }
        Some((place, entries, slots, prefs))
    }) else {
        // Until the dock has been shown once, say why it is not there; the 30-second refresh tries again.
        if STATE.with(|s| s.borrow().as_ref().is_some_and(|st| !st.shown)) {
            crate::log::note(
                "showing the dock",
                &"no display could be found for it yet, or its list could not be read",
            );
        }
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
    let wall: Option<Bgra> = kept.or_else(|| {
        wall_behind(
            (x, y, x + layout.w, y + layout.h),
            (work.x, work.x + work.w),
        )
    });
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
                crate::log::note("showing the dock", &"shown for the first time");
                // SAFETY: `hwnd` is the dock's own window, and this runs on its thread.
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
        }
    });
}

/// The desktop along a row of the screen, kept: the part of the desktop `across` (screen x, from and to) wide and as tall
/// as the dock's window, at the window's place. The picture is not Rostod's to change, and Windows is slow to give
/// it (about 70 ms), so it is kept for [`WALL_KEPT`] unless the desktop picture or the displays change.
struct WallBand {
    /// Screen pixels: left, top, right, bottom.
    rect: (i32, i32, i32, i32),
    taken: Instant,
    pixels: Bgra,
}

/// How long the picture behind the dock is trusted. The dock looks at its surroundings again every
/// [`REFRESH_MS`], so this is a little less than that: a wallpaper slideshow is caught as soon as it was.
const WALL_KEPT: Duration = Duration::from_secs(25);

/// What is behind the dock window `want` (screen pixels), taken from the kept band when it holds it, otherwise from
/// Windows, which also renews the band for the whole row `across`.
fn wall_behind(want: (i32, i32, i32, i32), across: (i32, i32)) -> Option<Bgra> {
    let kept = STATE.with(|s| {
        let s = s.borrow();
        let band = s.as_ref()?.band.as_ref()?;
        let inside = band.rect.0 <= want.0
            && band.rect.1 <= want.1
            && want.2 <= band.rect.2
            && want.3 <= band.rect.3;
        (inside && band.taken.elapsed() < WALL_KEPT)
            .then(|| wallpaper::crop(&band.pixels, (band.rect.0, band.rect.1), want))
            .flatten()
    });
    if kept.is_some() {
        return kept;
    }
    let rect = (across.0.min(want.0), want.1, across.1.max(want.2), want.3);
    let pixels = wallpaper::desktop_region(rect)?;
    // Windows gives less if part of the row is off the desktop, and then there is no telling where it is.
    let whole = i32::try_from(pixels.w).ok() == Some(rect.2 - rect.0)
        && i32::try_from(pixels.h).ok() == Some(rect.3 - rect.1);
    if !whole {
        return wallpaper::desktop_region(want);
    }
    let part = wallpaper::crop(&pixels, (rect.0, rect.1), want);
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            state.band = Some(WallBand {
                rect,
                taken: Instant::now(),
                pixels,
            });
        }
    });
    part
}

/// Hear when Windows writes a new wallpaper: it keeps the picture it shows (`TranscodedWallpaper`, and the slideshow's
/// and Spotlight's copies) under the user's Themes folder, so a write there means the desktop is about to look
/// different. The `WM_SETTINGCHANGE` for it is not sent for slideshows, which is why the folder is watched.
fn watch_wallpaper(handle: &Handle) {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return;
    };
    let themes = std::path::PathBuf::from(appdata).join(r"Microsoft\Windows\Themes");
    let handle = handle.clone();
    crate::watch::directories(vec![themes], move || handle.wallpaper_changed());
}

/// Take the kept desktop picture away, so the next layout asks for a fresh one.
fn forget_band() {
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            state.band = None;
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
        // an app that is starting hops, rising from its foot (or, at the top of the screen, hanging from it)
        for (i, spot) in frame.icons.iter_mut().enumerate() {
            let hop = state
                .keys
                .get(i)
                .and_then(|key| state.launching.get(key))
                .map_or(0.0, |since| motion::hop(since.elapsed().as_secs_f32()));
            let rise = hop * layout.icon * 0.4;
            spot.foot += if layout.flip { rise } else { -rise };
        }
        let mut fades = vec![1.0f32; frame.icons.len()];
        let mut clip = (0, i32::MAX);
        // the app being dragged leaves a faint place behind
        if let Some(item) = drag::lifted(state) {
            if let Some(fade) = fades.get_mut(item) {
                *fade = drag::LIFTED_FADE;
            }
        }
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
        let marked: Vec<bool> = state
            .keys
            .iter()
            .map(|key| state.running.contains(key))
            .collect();
        dockpaint::draw_running(&mut image, layout, &frame, &marked, &state.glows, &fades);
        dockpaint::draw_labels(&mut image, layout, &frame, &labels, &state.glows);
        if let Some(art) = state.label_art.get(&state.caption) {
            let raised = state.glows.iter().copied().fold(0.0, f32::max);
            dockpaint::draw_caption(&mut image, layout, &frame, art, 1.0 - raised);
        }
        drag::decorate(&mut image, layout, &frame, state);
        if state.reveal < 0.999 {
            image = dockpaint::hiding(&image, layout, state.reveal);
        }
        Some((image, state.origin))
    });
    if let Some((image, at)) = frame {
        present(hwnd, &image, at);
    } else {
        // A layered window that was never given a picture is shown but cannot be seen.
        crate::log::note("painting the dock", &"no picture could be made for it");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
