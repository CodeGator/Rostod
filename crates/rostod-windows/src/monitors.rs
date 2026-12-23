//! Display geometry, so the dock can sit on a chosen monitor.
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

use rostod_core::dock::MonitorChoice;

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
    // SAFETY: `EnumDisplayMonitors` calls `collect` before it returns, and `handles` outlives it.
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
    // SAFETY: `cbSize` is set to the size of `MONITORINFOEXW`, which starts with a `MONITORINFO`, so the cast is the one the
    // API documents. `raw` outlives the calls.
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
/// The monitor nearest `near` (a work area, as an earlier look at it), as it is now: its work area and its whole
/// area, in physical pixels. The work area is what is left after the taskbar and any other bars.
pub fn bounds_near(near: &WorkArea) -> Option<(WorkArea, WorkArea)> {
    // SAFETY: `info.cbSize` is set, and `info` outlives the call.
    unsafe {
        let hm = MonitorFromPoint(
            POINT {
                x: near.x + near.w / 2,
                y: near.y + near.h / 2,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hm, &mut info).as_bool() {
            return None;
        }
        let area = |r: RECT| WorkArea {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        };
        Some((area(info.rcWork), area(info.rcMonitor)))
    }
}

pub fn cursor_pos() -> Option<(i32, i32)> {
    // SAFETY: `point` is a valid `POINT` for `GetCursorPos` to write into.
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
    // SAFETY: `point` is a valid `POINT` for `GetCursorPos` to write into.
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

    fn monitor(device: &str, primary: bool) -> Monitor {
        Monitor {
            device: device.to_string(),
            primary,
            work: WorkArea {
                x: 0,
                y: 0,
                w: 1920,
                h: 1040,
            },
            scale: 1.25,
        }
    }

    fn two() -> Vec<Monitor> {
        vec![
            monitor(r"\\.\DISPLAY2", false),
            monitor(r"\\.\DISPLAY1", true),
        ]
    }

    #[test]
    fn the_primary_choice_finds_the_primary_whatever_its_place_in_the_list() {
        assert_eq!(
            resolve(&two(), &MonitorChoice::Primary).unwrap().device,
            r"\\.\DISPLAY1"
        );
    }

    #[test]
    fn a_named_display_is_found_without_regard_to_case() {
        let choice = MonitorChoice::Device(r"\\.\display2".to_string());
        assert_eq!(resolve(&two(), &choice).unwrap().device, r"\\.\DISPLAY2");
    }

    #[test]
    fn a_display_that_has_gone_falls_back_to_the_primary() {
        let choice = MonitorChoice::Device(r"\\.\DISPLAY9".to_string());
        assert_eq!(resolve(&two(), &choice).unwrap().device, r"\\.\DISPLAY1");
    }

    #[test]
    fn with_no_primary_flagged_the_first_display_will_do_and_with_none_there_is_none() {
        let none_primary = vec![monitor("A", false), monitor("B", false)];
        assert_eq!(
            resolve(&none_primary, &MonitorChoice::Primary)
                .unwrap()
                .device,
            "A"
        );
        assert!(resolve(&[], &MonitorChoice::Primary).is_none());
        assert!(resolve(&[], &MonitorChoice::Device("A".to_string())).is_none());
    }

    #[test]
    fn a_display_is_labelled_by_its_name_and_size_in_points() {
        let label = monitor(r"\\.\DISPLAY1", true).label();
        // 1920 px at 125 % is 1536 points; 1040 px is 832
        assert_eq!(label, "DISPLAY1 (1536×832) · primary");
        assert_eq!(
            monitor(r"\\.\DISPLAY2", false).label(),
            "DISPLAY2 (1536×832)"
        );
    }
}
