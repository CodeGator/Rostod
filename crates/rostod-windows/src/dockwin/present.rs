//! Handing a finished frame to the layered window.

use super::*;

/// Hand a premultiplied BGRA bitmap to the layered window, with its top-left at screen (`x`, `y`).
pub(crate) fn present(hwnd: HWND, image: &Bgra, (x, y): (i32, i32)) {
    // `Bgra`'s fields are public, so the pixel count is checked rather than assumed: the copy below trusts it.
    if image.w as usize * image.h as usize * 4 != image.data.len() {
        return;
    }
    // SAFETY: the DIB section is `image.w` x `image.h` x 4 bytes and `image.data` was checked above to be that long, so the
    // copy stays inside both. Every GDI object made here is released before the block ends.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: image.w as i32,
                biHeight: -(image.h as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        if let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bits.is_null() {
                std::ptr::copy_nonoverlapping(
                    image.data.as_ptr(),
                    bits as *mut u8,
                    image.data.len(),
                );
                let old = SelectObject(dc, bitmap.into());
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    hwnd,
                    Some(screen),
                    Some(&POINT { x, y }),
                    Some(&SIZE {
                        cx: image.w as i32,
                        cy: image.h as i32,
                    }),
                    Some(dc),
                    Some(&POINT { x: 0, y: 0 }),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                SelectObject(dc, old);
            }
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
    }
}
