//! Dragging an app. Along the dock, it is put somewhere else in the row; far enough off the dock, it becomes a
//! Windows drag, so letting go over the desktop or a folder makes a shortcut there, as dragging from the Start
//! menu does.

use windows::core::HSTRING;
use windows::Win32::System::Com::{CoTaskMemFree, IDataObject};
use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{IShellFolder, SHBindToParent, SHDoDragDrop, SHParseDisplayName};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG};

use super::*;
use crate::dockpaint::{draw_icon, fill_rrect, Frame};

/// How far the pointer has to go with the button down before a press becomes a drag, in px.
fn threshold() -> i32 {
    // SAFETY: takes a metric index and no pointers.
    unsafe { GetSystemMetrics(SM_CXDRAG) }.max(4)
}

/// How much of an icon's own size the pointer may stray from the row, up or down, before the drag leaves the dock.
const LEAVE_REACH: f32 = 1.2;

/// An app being dragged: which place in the row it came from, where the press began, and, once it has become a
/// drag, where the pointer is and which app it would go in front of or behind.
#[derive(Clone, Debug)]
pub(super) struct Drag {
    item: usize,
    key: String,
    start: (i32, i32),
    active: bool,
    pos: (f32, f32),
    target: Option<usize>,
}

/// Whether the pointer has gone far enough from where the button went down for it to be a drag and not a click.
fn passed(start: (i32, i32), now: (i32, i32), threshold: i32) -> bool {
    (now.0 - start.0).abs() >= threshold || (now.1 - start.1).abs() >= threshold
}

/// Whether the pointer is off the dock: outside its window, or so far from where the icon was picked up, across
/// the row, that it is plainly being taken somewhere else.
fn leaves(start_y: i32, (x, y): (f32, f32), (w, h): (f32, f32), reach: f32) -> bool {
    x < 0.0 || y < 0.0 || x > w || y > h || (y - start_y as f32).abs() > reach
}

/// Of the apps in the row, `(place, left edge, width)`, the one whose middle is nearest `x`: where a drag along the
/// row would drop. Past either end it is the end one.
fn nearest(apps: &[(usize, f32, f32)], x: f32) -> Option<usize> {
    apps.iter()
        .min_by(|a, b| {
            let (da, db) = ((a.1 + a.2 / 2.0 - x).abs(), (b.1 + b.2 / 2.0 - x).abs());
            da.total_cmp(&db)
        })
        .map(|app| app.0)
}

/// The press went down on `item`: it may turn into a drag if it is an app.
pub(super) fn begin(hwnd: HWND, item: usize, (x, y): (i32, i32)) {
    let Some(entry) = entry_at(item) else {
        return;
    };
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            state.drag = Some(Drag {
                item,
                key: entry.key,
                start: (x, y),
                active: false,
                pos: (x as f32, y as f32),
                target: None,
            });
        }
    });
    // So the moves keep coming when the pointer leaves the window.
    // SAFETY: `hwnd` is the dock's own window, and this runs on its thread.
    unsafe { SetCapture(hwnd) };
}

/// What a move of the pointer does to a press that may be a drag.
enum Move {
    /// There is no drag, or it has not gone far enough to be one.
    Nothing,
    /// It is a drag along the row, and the picture needs drawing again.
    Along,
    /// It has left the dock: hand it to Windows.
    Out(AppEntry),
}

/// The pointer moved with the button down. Whether the drag took the move (if not, it is an ordinary one).
pub(super) fn moved(hwnd: HWND, at: (i32, i32)) -> bool {
    let step = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        let drag = state.drag.as_mut()?;
        if !drag.active {
            if !passed(drag.start, at, threshold()) {
                return Some(Move::Nothing);
            }
            drag.active = true;
            // it is not a click any more
            state.pressed = None;
        }
        drag.pos = (at.0 as f32, at.1 as f32);
        let layout = state.layout.as_ref()?;
        let size = (layout.w as f32, layout.h as f32);
        if leaves(drag.start.1, drag.pos, size, layout.icon * LEAVE_REACH) {
            let entry = state.entries.iter().find(|e| e.key == drag.key)?.clone();
            return Some(Move::Out(entry));
        }
        let frame = layout.frame(&state.scales);
        let apps: Vec<(usize, f32, f32)> = state
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| matches!(slot, Slot::App(_)))
            .filter_map(|(i, _)| frame.icons.get(i).map(|spot| (i, spot.x, spot.size)))
            .collect();
        drag.target = nearest(&apps, drag.pos.0);
        Some(Move::Along)
    });
    match step {
        None => false,
        Some(Move::Nothing) => true,
        Some(Move::Along) => {
            hover(hwnd, Some(at));
            paint(hwnd);
            true
        }
        Some(Move::Out(entry)) => {
            export(hwnd, &entry);
            true
        }
    }
}

/// The button went up. Whether it ended a drag (which is then not a click).
pub(super) fn finish(hwnd: HWND) -> bool {
    let drag = STATE.with(|s| s.borrow_mut().as_mut().and_then(|st| st.drag.take()));
    // SAFETY: no arguments; releases the capture `begin` took, if it is still this window's.
    let _ = unsafe { ReleaseCapture() };
    let Some(drag) = drag.filter(|d| d.active) else {
        return false;
    };
    let target = drag.target.and_then(entry_at).filter(|e| e.key != drag.key);
    let handle = STATE.with(|s| s.borrow().as_ref().map(|st| st.handle.clone()));
    if let (Some(handle), Some(target)) = (handle, target) {
        handle.reorder(&drag.key, &target.key);
    }
    paint(hwnd);
    true
}

/// The system took the pointer away (a menu, another program): the drag is off.
pub(super) fn cancel() {
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            state.drag = None;
        }
    });
}

/// Whether a drag along the row is going on.
pub(super) fn active() -> bool {
    STATE.with(|s| {
        s.borrow()
            .as_ref()
            .is_some_and(|st| st.drag.as_ref().is_some_and(|d| d.active))
    })
}

/// What the drag adds to a frame: the place it would drop, and the app under the pointer.
pub(super) fn decorate(image: &mut Bgra, layout: &Layout, frame: &Frame, state: &State) {
    let Some(drag) = state.drag.as_ref().filter(|d| d.active) else {
        return;
    };
    if let Some(spot) = drag
        .target
        .filter(|&t| t != drag.item)
        .and_then(|t| frame.icons.get(t).map(|spot| (t, spot)))
    {
        let (t, spot) = spot;
        let x = if t > drag.item {
            spot.x + spot.size + layout.gap / 2.0
        } else {
            spot.x - layout.gap / 2.0
        };
        let top = if layout.flip {
            spot.foot
        } else {
            spot.foot - spot.size
        };
        let bar = 3.0 * layout.scale;
        fill_rrect(
            image,
            (x - bar / 2.0, top, bar, spot.size),
            bar / 2.0,
            (255, 255, 255, 0xD0),
        );
    }
    if let Some(Some(icon)) = state.icons.get(&drag.key) {
        let size = layout.icon * 1.15;
        draw_icon(
            image,
            icon,
            drag.pos.0 - size / 2.0,
            drag.pos.1 - size / 2.0,
            size,
        );
    }
}

/// How faint the app being dragged is where it was left in the row.
pub(super) const LIFTED_FADE: f32 = 0.25;

/// The place in the row of the app being dragged, once it is a drag.
pub(super) fn lifted(state: &State) -> Option<usize> {
    state.drag.as_ref().filter(|d| d.active).map(|d| d.item)
}

/// The drag has left the dock: end the one along the row, and start Windows' own with the app, so that letting go
/// over the desktop or a folder makes a shortcut. It returns when the button is up.
fn export(hwnd: HWND, entry: &AppEntry) {
    cancel();
    // SAFETY: no arguments; releases the capture `begin` took.
    let _ = unsafe { ReleaseCapture() };
    paint(hwnd);
    if let Err(why) = drag_out(hwnd, entry) {
        log::note("dragging an app out of the dock", &why);
        notice::show(format!("Rostod could not drag {} out ({why}).", entry.name));
    }
    // the pointer is somewhere else by now
    hover(hwnd, None);
    paint(hwnd);
}

/// Windows' drag of `entry`, through the shell's own data object for it, which is what Explorer and the desktop
/// know how to take: a shortcut file or a Store app alike.
fn drag_out(hwnd: HWND, entry: &AppEntry) -> windows::core::Result<()> {
    let name = HSTRING::from(entry.parsing_name());
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated and outlives the call; on success the shell hands back an ID list that is
    // freed below, once, with `CoTaskMemFree`.
    unsafe { SHParseDisplayName(&name, None, &mut pidl, 0, None)? };
    let result = (|| {
        let mut last: *mut ITEMIDLIST = std::ptr::null_mut();
        // SAFETY: `pidl` is the ID list from above, and `last` points into it, so it is used before the free.
        let folder: IShellFolder = unsafe { SHBindToParent(pidl, Some(&mut last))? };
        // SAFETY: `last` is one child of that folder; the call only reads it.
        let data: IDataObject = unsafe { folder.GetUIObjectOf(hwnd, &[last.cast_const()], None)? };
        // SAFETY: `data` is a live data object, and there is no custom drop source (the shell's own is used). The
        // call returns when the button is released or the drag is cancelled.
        unsafe { SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_LINK) }
            .map(|_| ())
    })();
    // SAFETY: `pidl` came from `SHParseDisplayName` and is freed once.
    unsafe { CoTaskMemFree(Some(pidl.cast_const().cast())) };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_becomes_a_drag_only_once_it_has_gone_a_little_way() {
        assert!(!passed((100, 50), (100, 50), 4));
        assert!(!passed((100, 50), (103, 52), 4));
        assert!(passed((100, 50), (104, 50), 4));
        assert!(
            passed((100, 50), (100, 46), 4),
            "up counts as well as across"
        );
        assert!(passed((100, 50), (60, 50), 4), "and to the left");
    }

    #[test]
    fn a_drag_leaves_the_dock_through_the_window_or_by_going_far_from_the_row() {
        let window = (600.0, 130.0);
        // along the row, at the height it was picked up
        assert!(!leaves(100, (300.0, 100.0), window, 58.0));
        // a little up or down is still the row
        assert!(!leaves(100, (300.0, 60.0), window, 58.0));
        // far up: taken off
        assert!(leaves(100, (300.0, 30.0), window, 58.0));
        // out of the window, any side
        assert!(leaves(100, (-1.0, 100.0), window, 58.0));
        assert!(leaves(100, (601.0, 100.0), window, 58.0));
        assert!(leaves(100, (300.0, -1.0), window, 58.0));
        assert!(leaves(100, (300.0, 131.0), window, 58.0));
    }

    #[test]
    fn a_drag_along_the_row_drops_at_the_nearest_app_even_past_the_ends() {
        // places 2, 3 and 4, each 48 wide with a gap of 8 between
        let apps = [(2, 100.0, 48.0), (3, 156.0, 48.0), (4, 212.0, 48.0)];
        assert_eq!(nearest(&apps, 124.0), Some(2));
        assert_eq!(nearest(&apps, 170.0), Some(3));
        assert_eq!(
            nearest(&apps, 205.0),
            Some(3),
            "closer to the middle one's centre"
        );
        assert_eq!(nearest(&apps, 5.0), Some(2), "before the first");
        assert_eq!(nearest(&apps, 900.0), Some(4), "after the last");
        assert_eq!(nearest(&[], 10.0), None);
    }
}
