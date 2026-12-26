//! The dock's preferences box: a glass popup like the menus, with a slider for how wide the dock may get and a
//! choice of the top or the bottom of the screen. Changes are reported as they are made (a drag is reported when
//! the button comes up), so the dock moves while the box is open. Esc, or anything else being activated, closes
//! it.

use std::cell::RefCell;
use std::sync::Once;

use rostod_core::dock::{Edge, MonitorChoice, Prefs, MAX_WIDTH, MIN_WIDTH};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, LoadCursorW, RegisterClassW,
    SetForegroundWindow, ShowWindow, IDC_ARROW, SW_SHOW, WM_ACTIVATE, WM_DESTROY, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_SYSKEYDOWN, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::dockmenu::{glass_panel, place_near, Anchor};
use crate::dockpaint::{blit_over, fill_rrect, stroke_rrect};
use crate::dockwin::present;
use crate::glass::Bgra;
use crate::monitors::{self, WorkArea};
use crate::startup;
use crate::text::{self, Font};

// Metrics in points.
const WIDTH: f32 = 340.0;
const HEIGHT: f32 = 544.0;
/// How wide the buttons on the display and shortcut rows are.
const PICK_W: f32 = 158.0;
const PAD: f32 = 22.0;
const KNOB: f32 = 9.0;
const TRACK_H: f32 = 4.0;
const VALUE_W: f32 = 52.0;
const BUTTON_H: f32 = 36.0;

/// Where everything is in the box, in device px.
#[derive(Clone, Debug, PartialEq)]
pub struct Geo {
    pub w: i32,
    pub h: i32,
    /// The slider's track: its left, its centre line and its length.
    pub track_x: f32,
    pub track_y: f32,
    pub track_w: f32,
    pub knob: f32,
    /// The Top and Bottom buttons: left, top, width, height.
    pub top: (f32, f32, f32, f32),
    pub bottom: (f32, f32, f32, f32),
    /// The Refresh icons button, along the bottom.
    pub refresh: (f32, f32, f32, f32),
    /// The auto-hide row, which is all one button.
    pub auto: (f32, f32, f32, f32),
    /// The keep-windows-clear row.
    pub reserve: (f32, f32, f32, f32),
    /// The start-at-sign-in row.
    pub login: (f32, f32, f32, f32),
    /// The return-to-the-first-page row.
    pub home: (f32, f32, f32, f32),
    /// The display and shortcut rows: the whole row, and the button at its right.
    pub display: (f32, f32, f32, f32),
    pub display_btn: (f32, f32, f32, f32),
    pub keys: (f32, f32, f32, f32),
    pub keys_btn: (f32, f32, f32, f32),
}

impl Geo {
    pub fn new(scale: f32) -> Geo {
        let s = scale;
        let w = WIDTH * s;
        let track_x = (PAD + KNOB) * s;
        let seg_w = (WIDTH - PAD * 2.0 - 8.0) / 2.0 * s;
        let seg_y = 150.0 * s;
        Geo {
            w: w.ceil() as i32,
            h: (HEIGHT * s).ceil() as i32,
            track_x,
            track_y: 94.0 * s,
            track_w: w - track_x - (PAD + VALUE_W) * s,
            knob: KNOB * s,
            top: (PAD * s, seg_y, seg_w, BUTTON_H * s),
            bottom: ((PAD + 8.0) * s + seg_w, seg_y, seg_w, BUTTON_H * s),
            auto: (PAD * s, 208.0 * s, w - PAD * 2.0 * s, 36.0 * s),
            reserve: (PAD * s, 252.0 * s, w - PAD * 2.0 * s, 36.0 * s),
            login: (PAD * s, 296.0 * s, w - PAD * 2.0 * s, 36.0 * s),
            home: (PAD * s, 340.0 * s, w - PAD * 2.0 * s, 36.0 * s),
            display: (PAD * s, 388.0 * s, w - PAD * 2.0 * s, 36.0 * s),
            display_btn: (w - (PAD + PICK_W) * s, 388.0 * s, PICK_W * s, 36.0 * s),
            keys: (PAD * s, 432.0 * s, w - PAD * 2.0 * s, 36.0 * s),
            keys_btn: (w - (PAD + PICK_W) * s, 432.0 * s, PICK_W * s, 36.0 * s),
            refresh: (
                PAD * s,
                (HEIGHT - PAD - BUTTON_H) * s,
                w - PAD * 2.0 * s,
                BUTTON_H * s,
            ),
        }
    }

    /// The width percent at window x `x`, to the nearest step and held to the range.
    pub fn value_at(&self, x: f32) -> u32 {
        let t = ((x - self.track_x) / self.track_w).clamp(0.0, 1.0);
        let raw = MIN_WIDTH as f32 + t * (MAX_WIDTH - MIN_WIDTH) as f32;
        Prefs::clamp_width(raw.round() as u32)
    }

    /// Where the knob's centre is for `value` percent.
    pub fn knob_x(&self, value: u32) -> f32 {
        let t =
            (value.clamp(MIN_WIDTH, MAX_WIDTH) - MIN_WIDTH) as f32 / (MAX_WIDTH - MIN_WIDTH) as f32;
        self.track_x + t * self.track_w
    }

    /// Whether (`x`, `y`) is on the slider: its track and the room round the knob.
    pub fn on_slider(&self, x: f32, y: f32) -> bool {
        x >= self.track_x - self.knob * 1.5
            && x <= self.track_x + self.track_w + self.knob * 1.5
            && (y - self.track_y).abs() <= self.knob * 1.6
    }
}

fn inside((l, t, w, h): (f32, f32, f32, f32), x: f32, y: f32) -> bool {
    x >= l && x < l + w && y >= t && y < t + h
}

/// What to show and where.
pub struct Request {
    pub prefs: Prefs,
    pub scale: f32,
    pub anchor: Anchor,
    pub work: WorkArea,
    /// Called with the preferences each time they are changed.
    pub on_change: Box<dyn FnMut(Prefs)>,
}

struct Box_ {
    prefs: Prefs,
    geo: Geo,
    scale: f32,
    glass: Bgra,
    origin: (i32, i32),
    dragging: bool,
    /// Whether Rostod starts when signing in, as the Run key has it.
    login: bool,
    /// Waiting for the keys of a new summon shortcut.
    recording: bool,
    on_change: Box<dyn FnMut(Prefs)>,
}

thread_local! {
    static BOX: RefCell<Option<Box_>> = const { RefCell::new(None) };
}

static REGISTER: Once = Once::new();

/// Show the box. One at a time. Must be called on the thread that runs the dock's messages.
pub fn show(request: Request) {
    close();
    let scale = if request.scale > 0.1 {
        request.scale
    } else {
        1.0
    };
    let geo = Geo::new(scale);
    let margin = (8.0 * scale) as i32;
    let (x, y) = place_near(request.anchor, (geo.w, geo.h), request.work, margin);
    let glass = glass_panel(geo.w, geo.h, (x, y), scale);

    // SAFETY: `GetModuleHandleW(None)` is this process's own module. `wc` and its class name outlive `RegisterClassW`,
    // and `proc` is an `extern "system"` window procedure.
    REGISTER.call_once(|| unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            lpszClassName: w!("RostodDockPrefs"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
    // SAFETY: the class was registered above and the names are static. The window is made on the dock's thread, which
    // pumps its messages.
    let hwnd = unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("RostodDockPrefs"),
            w!("Rostod dock preferences"),
            WS_POPUP,
            x,
            y,
            geo.w,
            geo.h,
            None,
            None,
            Some(module.into()),
            None,
        )
    };
    let Ok(hwnd) = hwnd else { return };
    BOX.with(|b| {
        *b.borrow_mut() = Some(Box_ {
            prefs: request.prefs,
            geo,
            scale,
            glass,
            origin: (x, y),
            dragging: false,
            login: startup::current(),
            recording: false,
            on_change: request.on_change,
        });
    });
    repaint(hwnd);
    // SAFETY: `hwnd` was just created on this thread and is still valid; these calls take no pointers.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Whether the box is up.
pub fn is_open() -> bool {
    BOX.with(|b| b.borrow().is_some())
}

/// Close the box if it is up.
pub fn close() {
    if BOX.with(|b| b.borrow().is_some()) {
        // SAFETY: `FindWindowW` is given a static class name and a null title. `DestroyWindow` acts only on windows of the
        // calling thread (the dock's, where the popups live) and fails harmlessly from any other.
        unsafe {
            if let Ok(h) = FindWindowW(w!("RostodDockPrefs"), windows::core::PCWSTR::null()) {
                let _ = DestroyWindow(h);
            }
        }
        BOX.with(|b| *b.borrow_mut() = None);
    }
}

/// The dock has moved (to the other edge, say): if the box is open, move it to rise from the new anchor too.
pub fn reanchor(anchor: Anchor, work: WorkArea) {
    let moved = BOX.with(|b| {
        let mut b = b.borrow_mut();
        let b = b.as_mut()?;
        let margin = (8.0 * b.scale) as i32;
        let at = place_near(anchor, (b.geo.w, b.geo.h), work, margin);
        if at == b.origin {
            return None;
        }
        b.origin = at;
        b.glass = glass_panel(b.geo.w, b.geo.h, at, b.scale);
        Some(())
    });
    if moved.is_some() {
        // SAFETY: `FindWindowW` is given a static class name and a null title; `h` is a live window, and this runs on the
        // dock's thread.
        unsafe {
            if let Ok(h) = FindWindowW(w!("RostodDockPrefs"), windows::core::PCWSTR::null()) {
                repaint(h);
            }
        }
    }
}

/// The displays in the order the button goes through them: the primary one first, then the rest left to right.
fn ordered(all: &[monitors::Monitor]) -> Vec<&monitors::Monitor> {
    let mut list: Vec<&monitors::Monitor> = all.iter().collect();
    list.sort_by_key(|m| (!m.primary, m.work.x, m.work.y));
    list
}

/// Where in that order the dock's display is, counting from 0. A display that cannot be found is the primary one,
/// which is where the dock goes then.
fn monitor_index(choice: &MonitorChoice, all: &[monitors::Monitor]) -> usize {
    let list = ordered(all);
    monitors::resolve(all, choice)
        .and_then(|m| list.iter().position(|x| x.device == m.device))
        .unwrap_or(0)
}

/// What the button says: `Monitor 1` for the primary display, `Monitor 2` for the next, and so on.
fn monitor_name(choice: &MonitorChoice, all: &[monitors::Monitor]) -> String {
    format!("Monitor {}", monitor_index(choice, all) + 1)
}

/// The display after the current one, round again after the last. The primary display is kept as `Primary`; the
/// others by the screen's own id, which Windows does not change from one start to the next.
fn next_monitor(current: &MonitorChoice, all: &[monitors::Monitor]) -> MonitorChoice {
    let list = ordered(all);
    if list.is_empty() {
        return MonitorChoice::Primary;
    }
    let next = (monitor_index(current, all) + 1) % list.len();
    if next == 0 {
        MonitorChoice::Primary
    } else {
        MonitorChoice::Device(list[next].key().to_string())
    }
}

/// The name `hotkey_from_text` knows a key by.
fn key_name(vk: u32) -> Option<String> {
    Some(match vk {
        0x20 => "space".to_string(),
        0x0D => "enter".to_string(),
        0x09 => "tab".to_string(),
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk)?.to_ascii_lowercase().to_string(),
        0x70..=0x7B => format!("f{}", vk - 0x70 + 1),
        _ => return None,
    })
}

/// `ctrl+alt+r` for a key press, when it can be a global shortcut: Ctrl or Alt must be held, so it never takes
/// ordinary typing.
fn shortcut_text(ctrl: bool, alt: bool, shift: bool, vk: u32) -> Option<String> {
    if !(ctrl || alt) {
        return None;
    }
    let mut parts = Vec::new();
    if ctrl {
        parts.push("ctrl".to_string());
    }
    if alt {
        parts.push("alt".to_string());
    }
    if shift {
        parts.push("shift".to_string());
    }
    parts.push(key_name(vk)?);
    Some(parts.join("+"))
}

/// Report the preferences as they stand.
fn changed() {
    // taken out while it runs, in case what it does comes back to the box
    let taken = BOX.with(|b| {
        let mut b = b.borrow_mut();
        let b = b.as_mut()?;
        let placeholder: Box<dyn FnMut(Prefs)> = Box::new(|_| {});
        Some((
            b.prefs.clone(),
            std::mem::replace(&mut b.on_change, placeholder),
        ))
    });
    if let Some((prefs, mut on_change)) = taken {
        on_change(prefs);
        BOX.with(|b| {
            if let Some(b) = b.borrow_mut().as_mut() {
                b.on_change = on_change;
            }
        });
    }
}

fn repaint(hwnd: HWND) {
    let frame = BOX.with(|b| {
        let b = b.borrow();
        let b = b.as_ref()?;
        let s = b.scale;
        let g = &b.geo;
        let mut img = b.glass.clone();
        let label =
            |img: &mut Bgra, text: &str, x: f32, y: f32, px: f32, rgb: (u8, u8, u8), bold: bool| {
                let mut font = Font::ui((px * s).round() as i32);
                if bold {
                    font = font.bold();
                }
                if let Some(t) = text::render(text, font, rgb) {
                    blit_over(img, &t, x as i32 - 2, y as i32 - 2, 1.0);
                }
            };
        let dim = (190, 196, 208);
        let white = (255, 255, 255);

        label(
            &mut img,
            "Dock preferences",
            PAD * s,
            16.0 * s,
            15.0,
            white,
            true,
        );

        // the slider
        label(
            &mut img,
            "Maximum width",
            PAD * s,
            54.0 * s,
            13.0,
            dim,
            false,
        );
        let value = format!("{}%", b.prefs.width);
        let vfont = Font::ui((14.0 * s).round() as i32);
        let (vw, vh) = text::measure(&value, vfont);
        label(
            &mut img,
            &value,
            g.w as f32 - PAD * s - vw as f32,
            g.track_y - vh as f32 / 2.0,
            14.0,
            white,
            false,
        );
        let kx = g.knob_x(b.prefs.width);
        let th = TRACK_H * s;
        fill_rrect(
            &mut img,
            (g.track_x, g.track_y - th / 2.0, g.track_w, th),
            th / 2.0,
            (255, 255, 255, 0x40),
        );
        fill_rrect(
            &mut img,
            (g.track_x, g.track_y - th / 2.0, kx - g.track_x, th),
            th / 2.0,
            (255, 190, 90, 0xE0),
        );
        fill_rrect(
            &mut img,
            (kx - g.knob, g.track_y - g.knob, g.knob * 2.0, g.knob * 2.0),
            g.knob,
            (250, 250, 250, 0xFF),
        );

        // the edge
        label(&mut img, "Position", PAD * s, 112.0 * s, 13.0, dim, false);
        for (rect, text, edge) in [
            (g.top, "Top", Edge::Top),
            (g.bottom, "Bottom", Edge::Bottom),
        ] {
            let on = b.prefs.edge == edge;
            fill_rrect(
                &mut img,
                rect,
                10.0 * s,
                if on {
                    (255, 190, 90, 0x58)
                } else {
                    (255, 255, 255, 0x1C)
                },
            );
            stroke_rrect(&mut img, rect, 10.0 * s, 0.0, true, move |_| {
                if on {
                    0xB0 as f32 / 255.0
                } else {
                    0x40 as f32 / 255.0
                }
            });
            let font = Font::ui((14.0 * s).round() as i32);
            let (tw, th) = text::measure(text, font);
            label(
                &mut img,
                text,
                rect.0 + (rect.2 - tw as f32) / 2.0,
                rect.1 + (rect.3 - th as f32) / 2.0,
                14.0,
                white,
                false,
            );
        }

        // two switches: a label and a toggle each
        for (row, text, on) in [
            (g.auto, "Hide when not in use", b.prefs.auto_hide),
            (g.reserve, "Keep windows clear of the dock", b.prefs.reserve),
            (g.login, "Start when I sign in", b.login),
            (g.home, "Back to Dock after a minute", b.prefs.return_home),
        ] {
            label(
                &mut img,
                text,
                row.0,
                row.1 + (row.3 - 18.0 * s) / 2.0,
                14.0,
                white,
                false,
            );
            let (sw, sh) = (44.0 * s, 24.0 * s);
            let switch = (row.0 + row.2 - sw, row.1 + (row.3 - sh) / 2.0, sw, sh);
            fill_rrect(
                &mut img,
                switch,
                sh / 2.0,
                if on {
                    (255, 190, 90, 0xE0)
                } else {
                    (255, 255, 255, 0x40)
                },
            );
            let kr = sh / 2.0 - 3.0 * s;
            let kx = if on {
                switch.0 + sw - sh / 2.0
            } else {
                switch.0 + sh / 2.0
            };
            fill_rrect(
                &mut img,
                (kx - kr, switch.1 + sh / 2.0 - kr, kr * 2.0, kr * 2.0),
                kr,
                (250, 250, 250, 0xFF),
            );
        }

        // the display and the shortcut: a label and a button each
        let pick = |img: &mut Bgra,
                    row: (f32, f32, f32, f32),
                    btn: (f32, f32, f32, f32),
                    name: &str,
                    text: &str,
                    lit: bool| {
            label(
                img,
                name,
                row.0,
                row.1 + (row.3 - 18.0 * s) / 2.0,
                14.0,
                white,
                false,
            );
            fill_rrect(
                img,
                btn,
                10.0 * s,
                if lit {
                    (255, 190, 90, 0x58)
                } else {
                    (255, 255, 255, 0x1C)
                },
            );
            stroke_rrect(img, btn, 10.0 * s, 0.0, true, move |_| {
                if lit {
                    0xB0 as f32 / 255.0
                } else {
                    0x40 as f32 / 255.0
                }
            });
            let font = Font::ui((13.0 * s).round() as i32);
            let (tw, th) = text::measure(text, font);
            label(
                img,
                text,
                btn.0 + (btn.2 - tw as f32) / 2.0,
                btn.1 + (btn.3 - th as f32) / 2.0,
                13.0,
                white,
                false,
            );
        };
        pick(
            &mut img,
            g.display,
            g.display_btn,
            "Display",
            &monitor_name(&b.prefs.monitor, &monitors::list()),
            false,
        );
        let keys_text = if b.recording {
            "Press the keys…".to_string()
        } else if b.prefs.hotkey.is_empty() {
            "None".to_string()
        } else if crate::dockwin::hotkey_ok() {
            crate::hotkey::pretty_hotkey(&b.prefs.hotkey)
        } else {
            "Taken: pick another".to_string()
        };
        pick(
            &mut img,
            g.keys,
            g.keys_btn,
            "Shortcut",
            &keys_text,
            b.recording,
        );

        // Refresh icons
        fill_rrect(&mut img, g.refresh, 10.0 * s, (255, 255, 255, 0x1C));
        stroke_rrect(&mut img, g.refresh, 10.0 * s, 0.0, true, |_| {
            0x40 as f32 / 255.0
        });
        let rfont = Font::ui((14.0 * s).round() as i32);
        let (rw, rh) = text::measure("Refresh icons", rfont);
        label(
            &mut img,
            "Refresh icons",
            g.refresh.0 + (g.refresh.2 - rw as f32) / 2.0,
            g.refresh.1 + (g.refresh.3 - rh as f32) / 2.0,
            14.0,
            white,
            false,
        );
        Some((img, b.origin))
    });
    if let Some((img, at)) = frame {
        present(hwnd, &img, at);
    }
}

fn client_xy(lparam: LPARAM) -> (f32, f32) {
    (
        ((lparam.0 & 0xFFFF) as i16) as f32,
        (((lparam.0 >> 16) & 0xFFFF) as i16) as f32,
    )
}

/// Set the width from a pointer at window x `x`; true if it changed.
fn drag_to(x: f32) -> bool {
    BOX.with(|b| {
        let mut b = b.borrow_mut();
        let Some(b) = b.as_mut() else { return false };
        let value = b.geo.value_at(x);
        let changed = value != b.prefs.width;
        b.prefs.width = value;
        changed
    })
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_LBUTTONDOWN => {
            let (x, y) = client_xy(lparam);
            let on_slider = BOX.with(|b| {
                let mut b = b.borrow_mut();
                let b = b.as_mut()?;
                let on = b.geo.on_slider(x, y);
                b.dragging = on;
                Some(on)
            });
            if on_slider == Some(true) {
                let _ = SetCapture(hwnd);
                drag_to(x);
                repaint(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let dragging = BOX.with(|b| b.borrow().as_ref().is_some_and(|b| b.dragging));
            if dragging {
                let (x, _) = client_xy(lparam);
                if drag_to(x) {
                    repaint(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = client_xy(lparam);
            let was_dragging = BOX.with(|b| {
                let mut b = b.borrow_mut();
                b.as_mut()
                    .map(|b| std::mem::replace(&mut b.dragging, false))
            });
            match was_dragging {
                Some(true) => {
                    let _ = ReleaseCapture();
                    changed();
                }
                Some(false) => {
                    let hit = BOX.with(|b| {
                        let mut b = b.borrow_mut();
                        let b = b.as_mut()?;
                        if inside(b.geo.refresh, x, y) {
                            if let Some(dock) = crate::dockwin::global() {
                                dock.refresh_icons();
                            }
                            return Some(false);
                        }
                        if inside(b.geo.login, x, y) {
                            let want = !b.login;
                            if let Err(why) = startup::set(want) {
                                crate::log::note("changing start at sign-in", &why);
                                crate::notice::show(format!(
                                    "Rostod could not change start at sign-in: {why}"
                                ));
                            }
                            b.login = startup::current();
                            return Some(false);
                        }
                        if inside(b.geo.display_btn, x, y) {
                            b.prefs.monitor = next_monitor(&b.prefs.monitor, &monitors::list());
                            return Some(true);
                        }
                        if inside(b.geo.keys_btn, x, y) {
                            b.recording = !b.recording;
                            return Some(false);
                        }
                        if inside(b.geo.home, x, y) {
                            b.prefs.return_home = !b.prefs.return_home;
                            return Some(true);
                        }
                        if inside(b.geo.reserve, x, y) {
                            b.prefs.reserve = !b.prefs.reserve;
                            return Some(true);
                        }
                        if inside(b.geo.auto, x, y) {
                            b.prefs.auto_hide = !b.prefs.auto_hide;
                            return Some(true);
                        }
                        let edge = if inside(b.geo.top, x, y) {
                            Edge::Top
                        } else if inside(b.geo.bottom, x, y) {
                            Edge::Bottom
                        } else {
                            return None;
                        };
                        let moved = b.prefs.edge != edge;
                        b.prefs.edge = edge;
                        Some(moved)
                    });
                    if let Some(moved) = hit {
                        repaint(hwnd);
                        if moved {
                            changed();
                        }
                    }
                }
                None => {}
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u32;
            let recording = BOX.with(|b| b.borrow().as_ref().is_some_and(|b| b.recording));
            if recording {
                if vk == VK_ESCAPE.0 as u32 {
                    BOX.with(|b| {
                        if let Some(b) = b.borrow_mut().as_mut() {
                            b.recording = false;
                        }
                    });
                    repaint(hwnd);
                } else {
                    let held = |k: u16| GetKeyState(k as i32) < 0;
                    let text =
                        shortcut_text(held(VK_CONTROL.0), held(VK_MENU.0), held(VK_SHIFT.0), vk);
                    if let Some(text) = text {
                        BOX.with(|b| {
                            if let Some(b) = b.borrow_mut().as_mut() {
                                b.prefs.hotkey = text;
                                b.recording = false;
                            }
                        });
                        changed();
                        repaint(hwnd);
                    }
                }
            } else if vk == VK_ESCAPE.0 as u32 {
                close();
            }
            LRESULT(0)
        }
        WM_ACTIVATE if wparam.0 & 0xFFFF == 0 => {
            close();
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rostod_core::dock::WIDTH_STEP;

    #[test]
    fn the_slider_maps_x_to_a_stepped_width_and_back() {
        let g = Geo::new(1.0);
        assert_eq!(g.value_at(g.track_x - 50.0), MIN_WIDTH);
        assert_eq!(g.value_at(g.track_x + g.track_w + 50.0), MAX_WIDTH);
        for v in (MIN_WIDTH..=MAX_WIDTH).step_by(WIDTH_STEP as usize) {
            assert_eq!(g.value_at(g.knob_x(v)), v, "{v}");
        }
        let mid = g.value_at(g.track_x + g.track_w / 2.0);
        assert!((60..=70).contains(&mid), "{mid}");
    }

    #[test]
    fn the_controls_do_not_overlap_and_fit_the_box() {
        let g = Geo::new(1.0);
        assert!(
            g.top.0 + g.top.2 < g.bottom.0,
            "a gap between Top and Bottom"
        );
        assert!(g.bottom.0 + g.bottom.2 <= g.w as f32);
        assert!(
            g.track_y + g.knob < g.top.1,
            "the slider is above the buttons"
        );
        assert!(
            g.top.1 + g.top.3 < g.auto.1,
            "the auto-hide row is below them"
        );
        assert!(
            g.auto.1 + g.auto.3 <= g.reserve.1,
            "the reserve row follows it"
        );
        assert!(g.reserve.1 + g.reserve.3 <= g.login.1);
        assert!(g.login.1 + g.login.3 <= g.home.1);
        assert!(g.home.1 + g.home.3 <= g.display.1);
        assert!(g.display.1 + g.display.3 <= g.keys.1);
        assert!(g.keys.1 + g.keys.3 < g.refresh.1, "Refresh is below that");
        assert!(g.display_btn.0 + g.display_btn.2 <= g.w as f32);
        assert!(g.refresh.1 + g.refresh.3 <= g.h as f32);
        assert!(g.on_slider(g.knob_x(50), g.track_y));
        assert!(!g.on_slider(g.knob_x(50), g.top.1));
        assert!(Geo::new(2.0).w > g.w);
    }

    fn screen(device: &str, id: &str, primary: bool, x: i32) -> monitors::Monitor {
        monitors::Monitor {
            device: device.to_string(),
            id: id.to_string(),
            name: "A very long name that would not fit the button".to_string(),
            primary,
            work: monitors::WorkArea {
                x,
                y: 0,
                w: 1920,
                h: 1040,
            },
            scale: 1.0,
        }
    }

    #[test]
    fn the_display_button_goes_round_the_displays() {
        // Windows lists them in any order; the button goes primary first, then left to right
        let all = vec![
            screen(r"\\.\DISPLAY2", "DELD124", false, 1920),
            screen(r"\\.\DISPLAY1", "VTKFFFF", true, 0),
        ];
        assert_eq!(monitor_name(&MonitorChoice::Primary, &all), "Monitor 1");
        // one press moves the dock: the primary display is not offered twice
        let two = next_monitor(&MonitorChoice::Primary, &all);
        assert_eq!(two, MonitorChoice::Device("DELD124".into()));
        assert_eq!(monitor_name(&two, &all), "Monitor 2");
        assert_eq!(next_monitor(&two, &all), MonitorChoice::Primary);
        // an old setting that names the primary by its device is still Monitor 1
        let old = MonitorChoice::Device(r"\\.\DISPLAY1".into());
        assert_eq!(monitor_name(&old, &all), "Monitor 1");
        assert_eq!(next_monitor(&old, &all), two);
        // a display that has gone is where the dock falls back to: the primary one
        let gone = MonitorChoice::Device("gone".into());
        assert_eq!(monitor_name(&gone, &all), "Monitor 1");
        assert_eq!(
            next_monitor(&MonitorChoice::Primary, &[]),
            MonitorChoice::Primary
        );
    }

    #[test]
    fn a_key_press_becomes_a_shortcut_the_app_can_register() {
        assert_eq!(
            shortcut_text(true, true, false, 0x20).as_deref(),
            Some("ctrl+alt+space")
        );
        assert_eq!(
            shortcut_text(true, false, true, 0x52).as_deref(),
            Some("ctrl+shift+r")
        );
        assert_eq!(
            shortcut_text(false, true, false, 0x71).as_deref(),
            Some("alt+f2")
        );
        assert_eq!(
            shortcut_text(false, false, true, 0x52),
            None,
            "needs Ctrl or Alt"
        );
        assert_eq!(
            shortcut_text(true, false, false, 0x25),
            None,
            "an arrow key"
        );
        for text in ["ctrl+alt+space", "ctrl+shift+r", "alt+f2", "ctrl+0"] {
            assert!(crate::hotkey::hotkey_from_text(text).is_some(), "{text}");
        }
    }
}
