//! The strip of the screen the dock can keep other windows out of.

use super::*;

/// Reserve a strip of the screen for the dock, or give it back (`None`). `want` is whether it is at the top, how
/// thick it is and the monitor's whole area. The shell moves the work area in by that much, so maximised windows
/// stop short of the dock; it tells the system again only when something changed.
pub(super) fn sync_appbar(hwnd: HWND, want: Option<(bool, i32, WorkArea)>) {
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
