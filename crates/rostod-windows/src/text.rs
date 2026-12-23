//! Text for the dock's windows, drawn with GDI into a bitmap the painters can place.
//!
//! GDI draws white text on black with grayscale smoothing; the brightness becomes the coverage, so the result is
//! the text's colour at that coverage, premultiplied, ready to lay over glass. (MacDock draws its labels the same
//! way.)

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextColor, ANTIALIASED_QUALITY, BITMAPINFO,
    BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, FF_DONTCARE, FW_NORMAL, HFONT, OUT_DEFAULT_PRECIS, TRANSPARENT,
};

use crate::glass::Bgra;

/// A typeface at a size, in device px.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Font {
    pub face: &'static str,
    pub px: i32,
    pub weight: i32,
}

impl Font {
    /// Windows' own UI face.
    pub fn ui(px: i32) -> Font {
        Font {
            face: "Segoe UI Variable Text",
            px,
            weight: FW_NORMAL.0 as i32,
        }
    }

    pub fn bold(self) -> Font {
        Font {
            weight: 600,
            ..self
        }
    }
}

/// Room left round the glyphs so a swash or an overhang is not cut off.
const PAD: i32 = 2;

unsafe fn make_font(font: Font) -> HFONT {
    let face: Vec<u16> = font.face.encode_utf16().chain(std::iter::once(0)).collect();
    CreateFontW(
        -font.px,
        0,
        0,
        0,
        font.weight,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        ANTIALIASED_QUALITY,
        FF_DONTCARE.0 as u32,
        PCWSTR(face.as_ptr()),
    )
}

/// The size `text` takes in `font`, without the padding `render` adds.
pub fn measure(text: &str, font: Font) -> (i32, i32) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: the DC and the font are made here, used only in this block, and released before it ends. `wide` outlives the call.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let hfont = make_font(font);
        let old = SelectObject(dc, hfont.into());
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(dc, &wide, &mut size);
        SelectObject(dc, old);
        let _ = DeleteObject(hfont.into());
        let _ = DeleteDC(dc);
        (size.cx, size.cy)
    }
}

/// `text` as premultiplied BGRA in colour `rgb`. `None` for no text.
pub fn render(text: &str, font: Font, (r, g, b): (u8, u8, u8)) -> Option<Bgra> {
    if text.is_empty() {
        return None;
    }
    let (tw, th) = measure(text, font);
    let (w, h) = (tw + PAD * 2, th + PAD * 2);
    if w <= 0 || h <= 0 {
        return None;
    }
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut out = Bgra::new(w as u32, h as u32)?;
    let surface = out.data.len();
    // SAFETY: the DC, bitmap and font are made here and released before the block ends. `bits` is the DIB section's surface,
    // `w` x `h` x 4 bytes, the length of `out.data`.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let drawn = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .ok()
            .map(|bitmap| {
                let old_bitmap = SelectObject(dc, bitmap.into());
                let hfont = make_font(font);
                let old_font = SelectObject(dc, hfont.into());
                // a fresh DIB is black
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(0x00FF_FFFF));
                let mut rect = RECT {
                    left: PAD,
                    top: PAD,
                    right: w,
                    bottom: h,
                };
                DrawTextW(
                    dc,
                    &mut wide,
                    &mut rect,
                    DT_LEFT | DT_NOPREFIX | DT_SINGLELINE,
                );
                if !bits.is_null() {
                    let px = std::slice::from_raw_parts(bits as *const u8, surface);
                    for (dst, src) in out
                        .data
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(px.as_chunks::<4>().0)
                    {
                        // white on black: brightness is coverage
                        let cover = src[0].max(src[1]).max(src[2]) as u32;
                        *dst = [
                            (b as u32 * cover / 255) as u8,
                            (g as u32 * cover / 255) as u8,
                            (r as u32 * cover / 255) as u8,
                            cover as u8,
                        ];
                    }
                }
                SelectObject(dc, old_font);
                let _ = DeleteObject(hfont.into());
                SelectObject(dc, old_bitmap);
                let _ = DeleteObject(bitmap.into());
            })
            .is_some();
        let _ = DeleteDC(dc);
        drawn.then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longer_text_and_bigger_type_measure_bigger() {
        let small = Font::ui(14);
        let (w1, h1) = measure("Tab", small);
        let (w2, _) = measure("Software tools", small);
        let (_, h3) = measure("Tab", Font::ui(28));
        assert!(w1 > 0 && h1 > 0);
        assert!(w2 > w1 * 2);
        assert!(h3 > h1);
    }

    #[test]
    fn text_renders_as_coloured_coverage_and_nothing_renders_nothing() {
        let img = render("Hello", Font::ui(20), (255, 128, 0)).expect("a bitmap");
        let (tw, th) = measure("Hello", Font::ui(20));
        assert_eq!((img.w as i32, img.h as i32), (tw + 4, th + 4));
        let lit = img
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 128)
            .count();
        assert!(lit > 40, "some pixels are inked: {lit}");
        // premultiplied: colour never exceeds coverage, and the colour is the one asked for (BGRA: R is big)
        assert!(img
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
        let solid = img
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .find(|p| p[3] > 240)
            .expect("a solid pixel");
        assert!(solid[2] > 200 && solid[0] < 20, "orange text: {solid:?}");
        assert!(render("", Font::ui(20), (255, 255, 255)).is_none());
    }
}
