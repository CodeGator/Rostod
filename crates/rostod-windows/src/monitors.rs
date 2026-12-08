//! Display geometry, so the panel can dock to an edge of a chosen monitor.
//!
//! Win32 reports physical pixels; the window is laid out in logical points, so
//! each monitor's work area is scaled by its own DPI before being used.

use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use rostod_core::settings::{Anchor, MonitorChoice};

/// `MONITORINFOF_PRIMARY`.
const PRIMARY: u32 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    /// `\\.\DISPLAY1` style device name, which is what the settings store.
    pub device: String,
    pub primary: bool,
    /// Usable area in physical pixels: the taskbar is excluded.
    pub work: WorkArea,
    pub scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Monitor {
    pub fn label(&self) -> String {
        let name = self.device.trim_start_matches(r"\\.\");
        let w = (self.work.w as f32 / self.scale).round() as i32;
        let h = (self.work.h as f32 / self.scale).round() as i32;
        format!(
            "{name} ({w}×{h}){}",
            if self.primary { " · primary" } else { "" }
        )
    }
}

pub fn list() -> Vec<Monitor> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut handles as *mut _ as isize),
        );
    }
    handles.into_iter().filter_map(info).collect()
}

/// Pick the monitor the settings ask for, falling back to the primary one.
pub fn resolve(all: &[Monitor], choice: &MonitorChoice) -> Option<Monitor> {
    let picked = match choice {
        MonitorChoice::Primary => all.iter().find(|monitor| monitor.primary),
        MonitorChoice::Cursor => cursor().as_ref().and_then(|wanted| {
            all.iter()
                .find(|monitor| monitor.device.eq_ignore_ascii_case(&wanted.device))
        }),
        MonitorChoice::Device(device) => all
            .iter()
            .find(|monitor| monitor.device.eq_ignore_ascii_case(device)),
    };

    picked
        .or_else(|| all.iter().find(|monitor| monitor.primary))
        .or_else(|| all.first())
        .cloned()
}

/// Logical top-left for a window of `size` sitting on one edge of the work
/// area. `Floating` keeps the old position: centred, a sixth of the way down.
pub fn anchor_pos(work: &WorkArea, scale: f32, size: (f32, f32), anchor: Anchor) -> (f32, f32) {
    let scale = if scale > 0.1 { scale } else { 1.0 };
    let (w, h) = size;
    let left = work.x as f32 / scale;
    let top = work.y as f32 / scale;
    let right = (work.x + work.w) as f32 / scale;
    let bottom = (work.y + work.h) as f32 / scale;
    let margin = 12.0;

    let x = match anchor {
        Anchor::Left => left + margin,
        Anchor::Right => right - margin - w,
        _ => (left + right - w) * 0.5,
    };
    let y = match anchor {
        Anchor::Top => top + margin,
        Anchor::Bottom => bottom - margin - h,
        Anchor::Center => top + (bottom - top) * 0.16,
        _ => (top + bottom - h) * 0.5,
    };

    (
        x.clamp(left, (right - w).max(left)),
        y.clamp(top, (bottom - h).max(top)),
    )
}

/// The panel's handle: the nub just outside the docked edge, centred on it, so
/// the panel can be opened without the keyboard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HandlePlace {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// How far the nub sits out of the panel, how long it is, and the gap that keeps
/// it clear of the panel's own outline.
const HANDLE_THICKNESS: f32 = 10.0;
const HANDLE_LENGTH: f32 = 46.0;
const HANDLE_GAP: f32 = 2.0;

/// Where the handle goes for a panel of `size` docked on `anchor`, in the same
/// logical points the panel is placed in. `None` when the panel floats: there
/// is no edge to hang it from.
pub fn handle_place(
    work: &WorkArea,
    scale: f32,
    size: (f32, f32),
    anchor: Anchor,
) -> Option<HandlePlace> {
    if anchor == Anchor::Center {
        return None;
    }

    let (px, py) = anchor_pos(work, scale, size, anchor);
    let (w, h) = size;
    let (thick, long, gap) = (HANDLE_THICKNESS, HANDLE_LENGTH, HANDLE_GAP);
    Some(match anchor {
        Anchor::Left => HandlePlace {
            x: px - gap - thick,
            y: py + (h - long) * 0.5,
            w: thick,
            h: long,
        },
        Anchor::Right => HandlePlace {
            x: px + w + gap,
            y: py + (h - long) * 0.5,
            w: thick,
            h: long,
        },
        Anchor::Top => HandlePlace {
            x: px + (w - long) * 0.5,
            y: py - gap - thick,
            w: long,
            h: thick,
        },
        Anchor::Bottom => HandlePlace {
            x: px + (w - long) * 0.5,
            y: py + h + gap,
            w: long,
            h: thick,
        },
        Anchor::Center => unreachable!("the floating panel has no handle"),
    })
}

unsafe extern "system" fn collect(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let handles = &mut *(data.0 as *mut Vec<HMONITOR>);
    handles.push(hmon);
    BOOL::from(true)
}

fn info(hmon: HMONITOR) -> Option<Monitor> {
    unsafe {
        let mut raw = MONITORINFOEXW::default();
        raw.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(hmon, &mut raw as *mut _ as *mut MONITORINFO).as_bool() {
            return None;
        }

        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let scale = if dx == 0 { 1.0 } else { dx as f32 / 96.0 };

        let work = raw.monitorInfo.rcWork;
        Some(Monitor {
            device: String::from_utf16_lossy(&raw.szDevice)
                .trim_end_matches('\0')
                .to_string(),
            primary: raw.monitorInfo.dwFlags & PRIMARY != 0,
            work: WorkArea {
                x: work.left,
                y: work.top,
                w: work.right - work.left,
                h: work.bottom - work.top,
            },
            scale,
        })
    }
}

/// Where the mouse pointer is, in physical screen pixels.
pub fn cursor_pos() -> Option<(i32, i32)> {
    unsafe {
        let mut point = POINT::default();
        if GetCursorPos(&mut point).is_err() {
            return None;
        }
        Some((point.x, point.y))
    }
}

/// The display under the mouse pointer.
fn cursor() -> Option<Monitor> {
    unsafe {
        let mut point = POINT::default();
        if GetCursorPos(&mut point).is_err() {
            return None;
        }
        info(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f32, f32) = (760.0, 600.0);

    fn primary() -> WorkArea {
        WorkArea {
            x: 0,
            y: 0,
            w: 1920,
            h: 1040,
        }
    }

    #[test]
    fn each_edge_hugs_its_side() {
        let work = primary();

        assert_eq!(anchor_pos(&work, 1.0, SIZE, Anchor::Left), (12.0, 220.0));
        assert_eq!(anchor_pos(&work, 1.0, SIZE, Anchor::Right), (1148.0, 220.0));
        assert_eq!(anchor_pos(&work, 1.0, SIZE, Anchor::Top), (580.0, 12.0));
        assert_eq!(anchor_pos(&work, 1.0, SIZE, Anchor::Bottom), (580.0, 428.0));
        assert_eq!(anchor_pos(&work, 1.0, SIZE, Anchor::Center), (580.0, 166.4));
    }

    #[test]
    fn a_scaled_monitor_is_measured_in_points() {
        // 200% display: the same logical placement out of double the pixels.
        let work = WorkArea {
            x: 0,
            y: 0,
            w: 3840,
            h: 2080,
        };
        assert_eq!(anchor_pos(&work, 2.0, SIZE, Anchor::Right), (1148.0, 220.0));
        assert_eq!(anchor_pos(&work, 2.0, SIZE, Anchor::Bottom).1, 428.0);
    }

    #[test]
    fn the_handle_hugs_the_docked_edge() {
        let work = primary();
        // The panel is 760x600, so it runs from 220 to 820 down the screen and
        // the nub is centred on that: 220 + (600 - 46) / 2.
        let middle = 497.0;

        let left = handle_place(&work, 1.0, SIZE, Anchor::Left).unwrap();
        assert_eq!((left.x, left.y), (0.0, middle));
        assert_eq!((left.w, left.h), (10.0, 46.0));

        // The right edge: the panel ends at 1148 + 760, so the nub sits at 1910.
        let right = handle_place(&work, 1.0, SIZE, Anchor::Right).unwrap();
        assert_eq!((right.x, right.y), (1910.0, middle));

        // A top or bottom dock turns it on its side.
        let top = handle_place(&work, 1.0, SIZE, Anchor::Top).unwrap();
        assert_eq!((top.x, top.y), (937.0, 0.0));
        assert_eq!((top.w, top.h), (46.0, 10.0));

        // A bottom dock puts the panel's foot at 1040 - 12, so the nub is
        // below it at 428 + 600 + 2.
        let bottom = handle_place(&work, 1.0, SIZE, Anchor::Bottom).unwrap();
        assert_eq!((bottom.x, bottom.y), (937.0, 1030.0));

        // A floating panel has nothing to hang a handle from.
        assert_eq!(handle_place(&work, 1.0, SIZE, Anchor::Center), None);
    }

    #[test]
    fn a_scaled_monitor_keeps_the_handle_in_points() {
        let work = WorkArea {
            x: 0,
            y: 0,
            w: 3840,
            h: 2080,
        };
        let right = handle_place(&work, 2.0, SIZE, Anchor::Right).unwrap();

        assert_eq!(right.x, 1910.0);
        assert_eq!(right.y, 497.0);
    }

    #[test]
    fn a_second_monitor_offsets_the_handle() {
        let work = WorkArea {
            x: 1920,
            y: 0,
            w: 1920,
            h: 1040,
        };
        let left = handle_place(&work, 1.0, SIZE, Anchor::Left).unwrap();

        assert_eq!(left.x, 1920.0);
    }
}
