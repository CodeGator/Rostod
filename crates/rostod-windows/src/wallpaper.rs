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

/// Where `want` (screen pixels) falls in the host window `host`, in the host's own pixels: `(x0, y0, x1, y1)`, held
/// inside the window and never inverted, so a rectangle that is partly or wholly off the desktop shrinks, to
/// nothing if it must, rather than reaching outside it.
fn region_in_host(want: &RECT, host: &RECT) -> (i32, i32, i32, i32) {
    let (w, h) = (host.right - host.left, host.bottom - host.top);
    let x0 = (want.left - host.left).clamp(0, w);
    let y0 = (want.top - host.top).clamp(0, h);
    let x1 = (want.right - host.left).clamp(x0, w);
    let y1 = (want.bottom - host.top).clamp(y0, h);
    (x0, y0, x1, y1)
}

/// Copy the `size` (width, height) block of 4-byte pixels at `from` (x, y) out of `all`, a bitmap `stride` pixels
/// wide, into `out`, row after row with no gap. `all` and `out` must be big enough, which a region inside the
/// window and an `out` made for it are.
fn copy_rows(
    all: &[u8],
    stride: usize,
    from: (usize, usize),
    size: (usize, usize),
    out: &mut [u8],
) {
    let (width, height) = size;
    for row in 0..height {
        let at = ((from.1 + row) * stride + from.0) * 4;
        let to = row * width * 4;
        out[to..to + width * 4].copy_from_slice(&all[at..at + width * 4]);
    }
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
    let (x0, y0, x1, y1) = region_in_host(&want, &r);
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
                    copy_rows(
                        all,
                        w as usize,
                        (x0 as usize, y0 as usize),
                        (cw as usize, (y1 - y0) as usize),
                        &mut out.data,
                    );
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn a_region_inside_the_desktop_is_the_same_region_in_the_hosts_pixels() {
        // a host that starts left of the screen's origin, as a second monitor to the left does
        let host = rect(-1920, 0, 1920, 1080);
        assert_eq!(
            region_in_host(&rect(100, 900, 500, 1000), &host),
            (2020, 900, 2420, 1000)
        );
    }

    #[test]
    fn a_region_off_the_desktop_shrinks_to_what_is_on_it() {
        let host = rect(0, 0, 1000, 500);
        assert_eq!(
            region_in_host(&rect(-50, -50, 100, 100), &host),
            (0, 0, 100, 100)
        );
        assert_eq!(
            region_in_host(&rect(900, 400, 1200, 700), &host),
            (900, 400, 1000, 500)
        );
        // wholly outside, on either side: nothing, but never a negative size
        assert_eq!(
            region_in_host(&rect(2000, 0, 2100, 100), &host),
            (1000, 0, 1000, 100)
        );
        assert_eq!(
            region_in_host(&rect(-300, 0, -200, 100), &host),
            (0, 0, 0, 100)
        );
        // an upside-down rectangle is empty rather than a panic
        assert_eq!(
            region_in_host(&rect(500, 400, 100, 100), &host),
            (500, 400, 500, 400)
        );
    }

    #[test]
    fn a_block_is_copied_out_of_a_bitmap_row_by_row() {
        // a 4 x 3 bitmap whose every pixel is its own index, as four equal bytes
        let all: Vec<u8> = (0..12u8).flat_map(|n| [n; 4]).collect();
        let mut out = vec![0u8; 2 * 2 * 4];
        copy_rows(&all, 4, (1, 1), (2, 2), &mut out);
        let pixels: Vec<u8> = out.chunks(4).map(|p| p[0]).collect();
        assert_eq!(pixels, [5, 6, 9, 10]);
        // the whole bitmap, and nothing
        let mut whole = vec![0u8; all.len()];
        copy_rows(&all, 4, (0, 0), (4, 3), &mut whole);
        assert_eq!(whole, all);
        copy_rows(&all, 4, (3, 2), (0, 0), &mut []);
    }
}
