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

use crate::settings::{Anchor, MonitorChoice};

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
pub fn anchor_pos(
    work: &WorkArea,
    scale: f32,
    size: (f32, f32),
    anchor: Anchor,
) -> (f32, f32) {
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

        assert_eq!(
            anchor_pos(&work, 1.0, SIZE, Anchor::Left),
            (12.0, 220.0)
        );
        assert_eq!(
            anchor_pos(&work, 1.0, SIZE, Anchor::Right),
            (1148.0, 220.0)
        );
        assert_eq!(anchor_pos(&work, 1.0, SIZE, Anchor::Top), (580.0, 12.0));
        assert_eq!(
            anchor_pos(&work, 1.0, SIZE, Anchor::Bottom),
            (580.0, 428.0)
        );
        assert_eq!(
            anchor_pos(&work, 1.0, SIZE, Anchor::Center),
            (580.0, 166.4)
        );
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
    fn a_second_monitor_is_offset_by_its_origin() {
        let work = WorkArea {
            x: 1920,
            y: 0,
            w: 1920,
            h: 1040,
        };
        assert_eq!(anchor_pos(&work, 1.0, SIZE, Anchor::Left).0, 1932.0);
        assert_eq!(anchor_pos(&work, 1.0, SIZE, Anchor::Right).0, 3068.0);
    }
}
