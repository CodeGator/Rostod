//! What the desktop shows right now, as pixels.
//!
//! The desktop window (Progman, or a WorkerW with a live-wallpaper layout) is rendered as it is on screen with
//! `PrintWindow`, so every kind of background works: a picture, a slideshow, Spotlight, a solid colour, a different
//! picture per monitor. Approach taken from MacDock (MIT, https://github.com/GodrezJr2/MacDock).

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowRect, IsHungAppWindow, IsWindowVisible,
};

use crate::glass::Bgra;

/// `PW_RENDERFULLCONTENT`: what DWM shows, DirectComposition content and child windows included.
const RENDER_FULL_CONTENT: u32 = 2;

/// The window the wallpaper is drawn in, and where it sits on screen.
fn desktop_host() -> Option<(HWND, RECT)> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let found = &mut *(l.0 as *mut Vec<HWND>);
        let mut class = [0u16; 16];
        let n = GetClassNameW(h, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        if (class == "Progman" || class == "WorkerW") && IsWindowVisible(h).as_bool() {
            found.push(h);
        }
        BOOL::from(true)
    }
    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: `EnumWindows` calls `each` before it returns, and `found` outlives it.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize));
    }
    // Top to bottom: the wallpaper is under everything else.
    found.into_iter().rev().find_map(|h| {
        let mut r = RECT::default();
        // SAFETY: `h` came from `EnumWindows` a moment ago and `r` is a valid `RECT`; if the window has gone the call fails and
        // it is skipped.
        unsafe { GetWindowRect(h, &mut r).ok()? };
        (r.right - r.left > 100 && r.bottom - r.top > 100).then_some((h, r))
    })
}

/// The part of the desktop inside `(left, top, right, bottom)` (screen pixels), at full resolution. `None` when Explorer is not
/// answering or the rect is off the desktop; the caller then draws a plain plate.
pub fn desktop_region((left, top, right, bottom): (i32, i32, i32, i32)) -> Option<Bgra> {
    let want = RECT {
        left,
        top,
        right,
        bottom,
    };
    let (host, r) = desktop_host()?;
    // PrintWindow waits for Explorer to paint.
    // SAFETY: takes only a window handle, no pointers.
    if unsafe { IsHungAppWindow(host) }.as_bool() {
        return None;
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    // The region, in the host window's own pixels.
    let x0 = (want.left - r.left).clamp(0, w);
    let y0 = (want.top - r.top).clamp(0, h);
    let x1 = (want.right - r.left).clamp(x0, w);
    let y1 = (want.bottom - r.top).clamp(y0, h);
    let (cw, ch) = ((x1 - x0) as u32, (y1 - y0) as u32);
    let mut out = Bgra::new(cw, ch)?;

    // SAFETY: the DC and the bitmap are made here and released before the block ends. `info` outlives `CreateDIBSection`.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let ok = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .ok()
            .map(|bitmap| {
                let old = SelectObject(dc, bitmap.into());
                let drawn =
                    PrintWindow(host, dc, PRINT_WINDOW_FLAGS(RENDER_FULL_CONTENT)).as_bool();
                let len = (w as usize)
                    .checked_mul(h as usize)
                    .and_then(|pixels| pixels.checked_mul(4));
                if let (true, false, Some(len)) = (drawn, bits.is_null(), len) {
                    // SAFETY: `bits` is the `w` x `h` x 4 byte surface of the DIB section selected into `dc`, and
                    // it stays alive until the `DeleteObject` below.
                    let all = std::slice::from_raw_parts(bits as *const u8, len);
                    for row in 0..(y1 - y0) as usize {
                        let from = (((y0 as usize + row) * w as usize) + x0 as usize) * 4;
                        let to = row * cw as usize * 4;
                        out.data[to..to + cw as usize * 4]
                            .copy_from_slice(&all[from..from + cw as usize * 4]);
                    }
                }
                SelectObject(dc, old);
                let _ = DeleteObject(bitmap.into());
                drawn
            })
            .unwrap_or(false);
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        if !ok {
            return None;
        }
    }
    // The desktop is opaque; GDI leaves the alpha at 0.
    out.data
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|p| p[3] = 255);
    Some(out)
}
