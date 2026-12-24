//! A glass popup menu for the dock: the same liquid glass as the dock's plate, darkened so light text reads on any
//! wallpaper, with a check column, separators, a hover highlight, and keyboard (arrows, Enter, Esc).
//!
//! It is a layered window of its own on the dock's thread. It takes the keyboard while it is up and closes when
//! anything else is activated, as a native menu does. What was chosen is reported to the closure it was given.

use std::cell::RefCell;
use std::sync::Once;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, LoadCursorW, RegisterClassW,
    SetForegroundWindow, ShowWindow, IDC_ARROW, SW_SHOW, WM_ACTIVATE, WM_DESTROY, WM_KEYDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use crate::dockpaint::{blit_over, draw_icon, fill_rrect, stroke_rrect};
use crate::dockwin::present;
use crate::glass::{self, Bgra};
use crate::icons::Pixels;
use crate::monitors::WorkArea;
use crate::text::{self, Font};
use crate::wallpaper;
use std::sync::Arc;

/// `WM_MOUSELEAVE`, which the headers keep in a part of the API the dock has no other use for.
const WM_MOUSELEAVE: u32 = 0x02A3;

/// One row.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u32,
    pub label: String,
    pub checked: bool,
    pub enabled: bool,
    pub separator: bool,
    /// A picture to the left of the label.
    pub icon: Option<Arc<Pixels>>,
}

impl Item {
    pub fn new(id: u32, label: impl Into<String>) -> Item {
        Item {
            id,
            label: label.into(),
            checked: false,
            enabled: true,
            separator: false,
            icon: None,
        }
    }

    pub fn separator() -> Item {
        Item {
            id: 0,
            label: String::new(),
            checked: false,
            enabled: false,
            separator: true,
            icon: None,
        }
    }

    pub fn checked(mut self, checked: bool) -> Item {
        self.checked = checked;
        self
    }

    pub fn icon(mut self, icon: Option<Arc<Pixels>>) -> Item {
        self.icon = icon;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Item {
        self.enabled = enabled;
        self
    }
}

/// Where a menu rises from: the point it is centred on, and whether it opens below that point (for a dock at the
/// top of the screen) instead of above.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub at: (i32, i32),
    pub below: bool,
}

/// What to show and where.
pub struct Request {
    pub items: Vec<Item>,
    pub scale: f32,
    /// The screen point the menu rises from: centred above it, or below if there is no room above.
    pub anchor: Anchor,
    /// The monitor's work area, which the menu stays inside.
    pub work: WorkArea,
    /// Called with the chosen item's id, once the menu has closed.
    pub on_pick: Box<dyn FnOnce(u32)>,
}

// Metrics in points.
const ROW: f32 = 30.0;
const SEPARATOR: f32 = 11.0;
const PAD_Y: f32 = 8.0;
const PAD_X: f32 = 14.0;
const CHECK: f32 = 24.0;
/// A row with a picture: its size, and the room it takes before the label.
const ICON_ROW: f32 = 34.0;
const ICON_PX: f32 = 24.0;
const ICON_COL: f32 = 32.0;
const TEXT_PX: f32 = 14.0;
const RADIUS: f32 = 14.0;
const BAND: f32 = 10.0;
const MIN_WIDTH: f32 = 190.0;
const INSET: f32 = 6.0;
/// How dark the glass is made, so white text reads on any wallpaper.
const DARKEN: u8 = 0x84;

/// Where the rows are, in device px of the menu window.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    /// Each row's top and height.
    pub rows: Vec<(f32, f32)>,
    /// How far the labels are moved right to make room for pictures; 0 when no row has one.
    pub lead: f32,
}

impl Layout {
    /// `text_widths` is the width of each row's label in device px.
    pub fn new(items: &[Item], text_widths: &[i32], scale: f32) -> Layout {
        let widest = text_widths.iter().copied().max().unwrap_or(0) as f32;
        let pictures = items.iter().any(|i| i.icon.is_some());
        let lead = if pictures { ICON_COL * scale } else { 0.0 };
        let w = (widest + lead + (PAD_X * 2.0 + CHECK + 8.0) * scale).max(MIN_WIDTH * scale);
        let mut y = PAD_Y * scale;
        let rows = items
            .iter()
            .map(|item| {
                let h = if item.separator {
                    SEPARATOR
                } else if pictures {
                    ICON_ROW
                } else {
                    ROW
                } * scale;
                let row = (y, h);
                y += h;
                row
            })
            .collect();
        Layout {
            w: w.ceil() as i32,
            h: (y + PAD_Y * scale).ceil() as i32,
            rows,
            lead,
        }
    }

    /// The row at window y, if it is one that can be chosen.
    pub fn row_at(&self, items: &[Item], y: f32) -> Option<usize> {
        self.rows
            .iter()
            .position(|(top, h)| y >= *top && y < top + h)
            .filter(|&i| items[i].enabled && !items[i].separator)
    }
}

/// Which row the arrow key moves to from `from`, skipping separators and disabled rows, wrapping round.
pub fn step(items: &[Item], from: Option<usize>, down: bool) -> Option<usize> {
    let n = items.len();
    let ok = |i: usize| items[i].enabled && !items[i].separator;
    if n == 0 || !(0..n).any(ok) {
        return None;
    }
    let mut i = match (from, down) {
        (Some(i), _) => i,
        (None, true) => n - 1,
        (None, false) => 0,
    };
    loop {
        i = if down { (i + 1) % n } else { (i + n - 1) % n };
        if ok(i) {
            return Some(i);
        }
    }
}

struct Menu {
    items: Vec<Item>,
    layout: Layout,
    scale: f32,
    /// The glass, painted once; the rest is drawn over a copy of it.
    glass: Bgra,
    texts: Vec<Option<Bgra>>,
    disabled: Vec<Option<Bgra>>,
    tick: Option<Bgra>,
    origin: (i32, i32),
    hover: Option<usize>,
    tracking: bool,
    on_pick: Option<Box<dyn FnOnce(u32)>>,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

static REGISTER: Once = Once::new();

/// Show a menu. One at a time: an open one closes first. Must be called on the thread that runs the dock's
/// messages.
pub fn show(request: Request) {
    close();
    let scale = if request.scale > 0.1 {
        request.scale
    } else {
        1.0
    };
    let font = Font::ui((TEXT_PX * scale).round() as i32);
    let texts: Vec<Option<Bgra>> = request
        .items
        .iter()
        .map(|i| text::render(&i.label, font, (255, 255, 255)))
        .collect();
    let disabled: Vec<Option<Bgra>> = request
        .items
        .iter()
        .map(|i| {
            (!i.enabled && !i.separator)
                .then(|| text::render(&i.label, font, (255, 255, 255)).map(dim))
                .flatten()
        })
        .collect();
    let widths: Vec<i32> = texts
        .iter()
        .map(|t| t.as_ref().map_or(0, |t| t.w as i32))
        .collect();
    let layout = Layout::new(&request.items, &widths, scale);
    let tick = text::render(
        "\u{2713}",
        Font {
            face: "Segoe UI Symbol",
            ..font
        },
        (255, 255, 255),
    );

    // Centred above the anchor, kept on the screen.
    let work = request.work;
    let margin = (8.0 * scale) as i32;
    let (x, y) = place_near(request.anchor, (layout.w, layout.h), work, margin);

    let base = glass_panel(layout.w, layout.h, (x, y), scale);

    // SAFETY: `GetModuleHandleW(None)` is this process's own module. `wc` and its class name outlive `RegisterClassW`,
    // and `proc` is an `extern "system"` window procedure.
    REGISTER.call_once(|| unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            lpszClassName: w!("RostodDockMenu"),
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
            w!("RostodDockMenu"),
            w!("Rostod dock menu"),
            WS_POPUP,
            x,
            y,
            layout.w,
            layout.h,
            None,
            None,
            Some(module.into()),
            None,
        )
    };
    let Ok(hwnd) = hwnd else { return };

    MENU.with(|m| {
        *m.borrow_mut() = Some(Menu {
            items: request.items,
            layout,
            scale,
            glass: base,
            texts,
            disabled,
            tick,
            origin: (x, y),
            hover: None,
            tracking: false,
            on_pick: Some(request.on_pick),
        });
    });
    repaint(hwnd);
    // SAFETY: `hwnd` was just created on this thread and is still valid; these calls take no pointers.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// The largest panel side (px) that is made.
const MOST_PANEL: i32 = 16_384;

/// A `w` x `h` px panel of the dock's liquid glass, darkened so light text reads on any wallpaper, over the
/// desktop where its top-left will be (`origin`, screen px): bent at the rim, with an outline and a light rim.
pub(crate) fn glass_panel(w: i32, h: i32, origin: (i32, i32), scale: f32) -> Bgra {
    // A size that is zero, negative or absurd must not abort the program (release builds abort on a panic, and a
    // negative size cast to `u32` would ask for gigabytes): it is held to what a panel can be.
    let (w, h) = (w.clamp(1, MOST_PANEL), h.clamp(1, MOST_PANEL));
    let (x, y) = origin;
    let wall = wallpaper::desktop_region((x, y, x + w, y + h));
    let rect = (0.0, 0.0, w as f32, h as f32);
    let radius = RADIUS * scale;
    let mut base = Bgra::new(w as u32, h as u32).expect("a panel is held to a size above");
    let glass_layer = wall
        .as_ref()
        .and_then(|w| glass::liquid_glass(w, rect, radius, BAND * scale, (0.0, 0.0), (0.0, 0.0)));
    match glass_layer {
        Some((mut layer, gx, gy)) => {
            glass::tint(&mut layer, (0, 0, 0, DARKEN));
            for j in 0..layer.h as i32 {
                for i in 0..layer.w as i32 {
                    let (dx, dy) = (gx + i, gy + j);
                    if dx >= 0 && dy >= 0 && dx < base.w as i32 && dy < base.h as i32 {
                        let s = ((j * layer.w as i32 + i) * 4) as usize;
                        let d = (dy as usize * base.w as usize + dx as usize) * 4;
                        base.data[d..d + 4].copy_from_slice(&layer.data[s..s + 4]);
                    }
                }
            }
        }
        None => fill_rrect(&mut base, rect, radius, (36, 32, 32, 235)),
    }
    stroke_rrect(&mut base, rect, radius, 0.0, false, |_| 0x48 as f32 / 255.0);
    stroke_rrect(&mut base, rect, radius, 1.0, true, |t| {
        (0x55 as f32 + (0x14 as f32 - 0x55 as f32) * t) / 255.0
    });
    base
}

/// Where a `size` popup goes: centred on the anchor across, above it or below it, kept inside the work area. If
/// it will not fit on the side it wants, it goes on the other.
pub(crate) fn place_near(
    anchor: Anchor,
    (w, h): (i32, i32),
    work: WorkArea,
    margin: i32,
) -> (i32, i32) {
    let x = (anchor.at.0 - w / 2).clamp(
        work.x + margin,
        (work.x + work.w - w - margin).max(work.x + margin),
    );
    let above = anchor.at.1 - h;
    let below = anchor.at.1;
    let fits_above = above >= work.y + margin;
    let fits_below = below + h <= work.y + work.h - margin;
    let y = if anchor.below {
        if fits_below || !fits_above {
            below
        } else {
            above
        }
    } else if fits_above || !fits_below {
        above.max(work.y + margin)
    } else {
        below
    };
    (x, y)
}

/// Dim a text bitmap, for a row that cannot be chosen.
fn dim(mut t: Bgra) -> Bgra {
    for b in &mut t.data {
        *b = (*b as f32 * 0.4) as u8;
    }
    t
}

/// Whether a menu is up.
pub fn is_open() -> bool {
    MENU.with(|m| m.borrow().is_some())
}

/// Close the menu if one is up, without choosing anything.
pub fn close() {
    let hwnd = MENU.with(|m| m.borrow().as_ref().map(|_| ()));
    if hwnd.is_some() {
        // the window is found by class: there is at most one
        // SAFETY: `FindWindowW` is given a static class name and a null title. `DestroyWindow` acts only on windows of the
        // calling thread (the dock's, where the popups live) and fails harmlessly from any other.
        unsafe {
            if let Ok(h) = windows::Win32::UI::WindowsAndMessaging::FindWindowW(
                w!("RostodDockMenu"),
                windows::core::PCWSTR::null(),
            ) {
                let _ = DestroyWindow(h);
            }
        }
        MENU.with(|m| *m.borrow_mut() = None);
    }
}

/// Paint the menu as it stands (glass, highlight, rows) and hand it to the window.
fn repaint(hwnd: HWND) {
    let frame = MENU.with(|m| {
        let m = m.borrow();
        let menu = m.as_ref()?;
        let s = menu.scale;
        let mut img = menu.glass.clone();
        for (i, item) in menu.items.iter().enumerate() {
            let (top, h) = menu.layout.rows[i];
            if item.separator {
                fill_rrect(
                    &mut img,
                    (
                        PAD_X * s,
                        top + h / 2.0,
                        menu.layout.w as f32 - PAD_X * 2.0 * s,
                        s.max(1.0),
                    ),
                    0.5,
                    (255, 255, 255, 0x38),
                );
                continue;
            }
            if menu.hover == Some(i) {
                fill_rrect(
                    &mut img,
                    (
                        INSET * s,
                        top + 1.0,
                        menu.layout.w as f32 - INSET * 2.0 * s,
                        h - 2.0,
                    ),
                    8.0 * s,
                    (255, 255, 255, 0x34),
                );
            }
            let label = if item.enabled {
                menu.texts[i].as_ref()
            } else {
                menu.disabled[i].as_ref()
            };
            if let Some(t) = label {
                let ty = top + (h - t.h as f32) / 2.0;
                blit_over(
                    &mut img,
                    t,
                    ((PAD_X + CHECK) * s + menu.layout.lead) as i32,
                    ty as i32,
                    1.0,
                );
            }
            if let Some(icon) = &item.icon {
                let size = ICON_PX * s;
                let x = (PAD_X + CHECK) * s;
                draw_icon(&mut img, icon, x, top + (h - size) / 2.0, size);
            }
            if item.checked {
                if let Some(t) = &menu.tick {
                    let ty = top + (h - t.h as f32) / 2.0;
                    blit_over(&mut img, t, (PAD_X * s) as i32, ty as i32, 1.0);
                }
            }
        }
        Some((img, menu.origin))
    });
    if let Some((img, at)) = frame {
        present(hwnd, &img, at);
    }
}

/// Choose row `i`: close, then report.
fn pick(i: usize) {
    let chosen = MENU.with(|m| {
        let mut m = m.borrow_mut();
        let menu = m.as_mut()?;
        let id = menu.items.get(i).map(|item| item.id)?;
        Some((id, menu.on_pick.take()))
    });
    close();
    if let Some((id, Some(on_pick))) = chosen {
        on_pick(id);
    }
}

fn client_y(lparam: LPARAM) -> f32 {
    (((lparam.0 >> 16) & 0xFFFF) as i16) as f32
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_MOUSEMOVE => {
            let y = client_y(lparam);
            let changed = MENU.with(|m| {
                let mut m = m.borrow_mut();
                let menu = m.as_mut()?;
                if !menu.tracking {
                    menu.tracking = true;
                    let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    });
                }
                let row = menu.layout.row_at(&menu.items, y);
                (row != menu.hover).then(|| menu.hover = row)
            });
            if changed.is_some() {
                repaint(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = MENU.with(|m| {
                let mut m = m.borrow_mut();
                let menu = m.as_mut()?;
                menu.tracking = false;
                menu.hover.take()
            });
            if changed.is_some() {
                repaint(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let y = client_y(lparam);
            let row = MENU.with(|m| {
                let m = m.borrow();
                let menu = m.as_ref()?;
                menu.layout.row_at(&menu.items, y)
            });
            if let Some(row) = row {
                pick(row);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u16;
            if key == VK_ESCAPE.0 {
                close();
            } else if key == VK_DOWN.0 || key == VK_UP.0 {
                MENU.with(|m| {
                    if let Some(menu) = m.borrow_mut().as_mut() {
                        menu.hover = step(&menu.items, menu.hover, key == VK_DOWN.0);
                    }
                });
                repaint(hwnd);
            } else if key == VK_RETURN.0 {
                if let Some(row) = MENU.with(|m| m.borrow().as_ref().and_then(|menu| menu.hover)) {
                    pick(row);
                }
            }
            LRESULT(0)
        }
        // Anything else coming to the front takes the menu away.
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

    fn items() -> Vec<Item> {
        vec![
            Item::new(1, "Software").checked(true),
            Item::new(2, "Music"),
            Item::separator(),
            Item::new(3, "New tab"),
            Item::new(4, "Delete tab").enabled(false),
        ]
    }

    #[test]
    fn a_popup_opens_on_the_side_it_wants_and_falls_back_to_the_other() {
        let work = WorkArea {
            x: 0,
            y: 0,
            w: 1000,
            h: 800,
        };
        let up = Anchor {
            at: (500, 700),
            below: false,
        };
        assert_eq!(place_near(up, (200, 300), work, 8), (400, 400));
        // no room above: below it
        let low = Anchor {
            at: (500, 100),
            below: false,
        };
        assert_eq!(place_near(low, (200, 300), work, 8), (400, 100));
        let down = Anchor {
            at: (500, 100),
            below: true,
        };
        assert_eq!(place_near(down, (200, 300), work, 8), (400, 100));
        // no room below: above it
        let bottom = Anchor {
            at: (500, 700),
            below: true,
        };
        assert_eq!(place_near(bottom, (200, 300), work, 8), (400, 400));
        // kept inside across
        let edge = Anchor {
            at: (10, 700),
            below: false,
        };
        assert_eq!(place_near(edge, (200, 300), work, 8).0, 8);
    }

    #[test]
    fn the_menu_is_as_wide_as_its_widest_row_and_as_tall_as_its_rows() {
        let layout = Layout::new(&items(), &[80, 60, 0, 70, 90], 1.0);
        assert!(
            layout.w as f32 >= MIN_WIDTH,
            "never narrower than the minimum"
        );
        let wide = Layout::new(&items(), &[400, 60, 0, 70, 90], 1.0);
        assert!(wide.w as f32 > 400.0 + CHECK);
        let rows_h: f32 = layout.rows.iter().map(|r| r.1).sum();
        assert_eq!(layout.h as f32, (rows_h + PAD_Y * 2.0).ceil());
        // a separator is shorter than a row, and the rows are in order, touching
        assert!(layout.rows[2].1 < layout.rows[1].1);
        assert_eq!(layout.rows[1].0 + layout.rows[1].1, layout.rows[2].0);
        assert!(Layout::new(&items(), &[80, 60, 0, 70, 90], 2.0).h > layout.h);
    }

    #[test]
    fn only_a_row_that_can_be_chosen_is_found_under_the_pointer() {
        let items = items();
        let layout = Layout::new(&items, &[80, 60, 0, 70, 90], 1.0);
        let mid = |i: usize| layout.rows[i].0 + layout.rows[i].1 / 2.0;
        assert_eq!(layout.row_at(&items, mid(0)), Some(0));
        assert_eq!(layout.row_at(&items, mid(3)), Some(3));
        assert_eq!(layout.row_at(&items, mid(2)), None, "a separator");
        assert_eq!(layout.row_at(&items, mid(4)), None, "a disabled row");
        assert_eq!(layout.row_at(&items, 1.0), None, "the padding");
    }

    #[test]
    fn the_arrow_keys_skip_separators_and_disabled_rows_and_wrap() {
        let items = items();
        assert_eq!(step(&items, None, true), Some(0));
        assert_eq!(step(&items, Some(0), true), Some(1));
        assert_eq!(step(&items, Some(1), true), Some(3), "over the separator");
        assert_eq!(
            step(&items, Some(3), true),
            Some(0),
            "past the disabled row and round"
        );
        assert_eq!(
            step(&items, Some(0), false),
            Some(3),
            "up from the top wraps to the last usable row"
        );
        assert_eq!(
            step(&items, None, false),
            Some(3),
            "with nothing chosen, up goes to the last usable row"
        );
        assert_eq!(step(&[Item::separator()], None, true), None);
        assert_eq!(step(&[], None, true), None);
    }
}
