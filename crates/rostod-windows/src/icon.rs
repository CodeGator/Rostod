//! Rostod's icon: a glass dock on a deep blue tile, three app icons on it with the middle one magnified, the way
//! the dock itself behaves. It is drawn here at any size (so the tray gets a crisp 32 px one and the icon file
//! carries every size Windows asks for), with no image files to keep in step.

use std::path::Path;

/// Samples per pixel along each axis; the edges are smooth at any size.
const SAMPLES: u32 = 4;
/// The sizes the icon file carries.
const SIZES: [usize; 6] = [16, 24, 32, 48, 64, 128];

type Rgb = (f32, f32, f32);

/// `a` mixed towards `b` by `t`.
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    (
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        a.2 + (b.2 - a.2) * t,
    )
}

/// Signed distance from (`x`, `y`) to a rounded rectangle centred at (`cx`, `cy`): negative inside.
fn rrect(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (x - cx).abs() - (hw - r);
    let qy = (y - cy).abs() - (hh - r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// The icon's colour at (`x`, `y`) in the unit square, or `None` outside the tile.
fn shade(x: f32, y: f32) -> Option<Rgb> {
    // the tile
    if rrect(x, y, 0.5, 0.5, 0.5, 0.5, 0.22) > 0.0 {
        return None;
    }
    let mut c = mix((70.0, 104.0, 226.0), (20.0, 26.0, 70.0), y.powf(0.9));
    // a soft sheen across the top
    if y < 0.5 {
        c = mix(c, (255.0, 255.0, 255.0), 0.12 * (1.0 - y / 0.5));
    }

    // the glass plate the icons stand on
    let plate = rrect(x, y, 0.5, 0.67, 0.4, 0.15, 0.14);
    if plate <= 0.0 {
        c = mix(c, (255.0, 255.0, 255.0), 0.24);
        // a bright rim, brighter along the top where the light catches it
        if plate > -0.018 {
            let lit = if y < 0.67 { 0.6 } else { 0.22 };
            c = mix(c, (255.0, 255.0, 255.0), lit);
        }
    }

    // the apps: they share a baseline, and the middle one is the one under the pointer
    let base = 0.755;
    let apps: [(f32, f32, Rgb, Rgb); 3] = [
        (0.27, 0.17, (255.0, 190.0, 80.0), (240.0, 120.0, 40.0)),
        (0.50, 0.25, (255.0, 255.0, 255.0), (206.0, 220.0, 250.0)),
        (0.73, 0.17, (90.0, 226.0, 190.0), (30.0, 150.0, 170.0)),
    ];
    for (i, (cx, size, top, bottom)) in apps.into_iter().enumerate() {
        let cy = base - size / 2.0;
        let d = rrect(x, y, cx, cy, size / 2.0, size / 2.0, size * 0.24);
        if d <= 0.0 {
            c = mix(
                top,
                bottom,
                ((y - (cy - size / 2.0)) / size).clamp(0.0, 1.0),
            );
            // the middle one carries the launcher's grid of dots
            if i == 1 {
                let pitch = size * 0.27;
                for row in -1..=1 {
                    for col in -1..=1 {
                        let (dx, dy) =
                            (x - (cx + col as f32 * pitch), y - (cy + row as f32 * pitch));
                        if dx.hypot(dy) <= size * 0.075 {
                            c = (46.0, 66.0, 150.0);
                        }
                    }
                }
            }
        }
    }
    Some(c)
}

/// The icon at `size` x `size`, as straight RGBA bytes.
pub fn rgba_at(size: usize) -> Vec<u8> {
    let mut rgba = vec![0u8; size * size * 4];
    let count = (SAMPLES * SAMPLES) as f32;
    for py in 0..size {
        for px in 0..size {
            let (mut covered, mut sum) = (0.0_f32, (0.0_f32, 0.0_f32, 0.0_f32));
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    if let Some(c) = shade(x, y) {
                        covered += 1.0;
                        sum = (sum.0 + c.0, sum.1 + c.1, sum.2 + c.2);
                    }
                }
            }
            if covered == 0.0 {
                continue;
            }
            let at = (py * size + px) * 4;
            rgba[at] = (sum.0 / covered).round() as u8;
            rgba[at + 1] = (sum.1 / covered).round() as u8;
            rgba[at + 2] = (sum.2 / covered).round() as u8;
            rgba[at + 3] = (covered / count * 255.0).round() as u8;
        }
    }
    rgba
}

/// The tray's icon: 32 x 32 RGBA.
pub fn rgba() -> Vec<u8> {
    rgba_at(32)
}

/// A Windows icon file holding every size, for shortcuts, the installer and the taskbar.
pub fn ico() -> Vec<u8> {
    let mut images: Vec<Vec<u8>> = Vec::new();
    for size in SIZES {
        let pixels = rgba_at(size);
        let mask_row = size.div_ceil(32) * 4; // 1 bit per pixel, each row padded to 4 bytes
        let mut image = Vec::new();
        // BITMAPINFOHEADER; the height covers the colour and mask halves.
        image.extend_from_slice(&40u32.to_le_bytes());
        image.extend_from_slice(&(size as i32).to_le_bytes());
        image.extend_from_slice(&((size * 2) as i32).to_le_bytes());
        image.extend_from_slice(&1u16.to_le_bytes());
        image.extend_from_slice(&32u16.to_le_bytes());
        image.extend_from_slice(&0u32.to_le_bytes());
        image.extend_from_slice(&((size * size * 4) as u32).to_le_bytes());
        image.extend_from_slice(&[0; 16]);
        // Colour data, bottom row first, as BGRA.
        for y in (0..size).rev() {
            for x in 0..size {
                let at = (y * size + x) * 4;
                image.extend_from_slice(&[
                    pixels[at + 2],
                    pixels[at + 1],
                    pixels[at],
                    pixels[at + 3],
                ]);
            }
        }
        // AND mask: transparency is handled by the alpha channel.
        image.extend(std::iter::repeat_n(0u8, mask_row * size));
        images.push(image);
    }

    let mut ico = Vec::new();
    // ICONDIR
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&(SIZES.len() as u16).to_le_bytes());
    // ICONDIRENTRYs
    let mut offset = 6 + 16 * SIZES.len();
    for (size, image) in SIZES.iter().zip(&images) {
        ico.push(*size as u8);
        ico.push(*size as u8);
        ico.push(0);
        ico.push(0);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(image.len() as u32).to_le_bytes());
        ico.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += image.len();
    }
    for image in images {
        ico.extend_from_slice(&image);
    }
    ico
}

/// Write the icon file, creating its folder if needed.
pub fn write_ico(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, ico())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corners_are_clear_and_the_middle_is_solid() {
        let pixels = rgba_at(64);
        assert_eq!(pixels.len(), 64 * 64 * 4);
        assert_eq!(pixels[3], 0, "the top-left corner is outside the tile");
        let middle = (40 * 64 + 32) * 4;
        assert_eq!(pixels[middle + 3], 255);
    }

    #[test]
    fn the_middle_app_is_the_largest_and_lit() {
        let pixels = rgba_at(128);
        let at = |x: usize, y: usize| {
            let i = (y * 128 + x) * 4;
            (pixels[i], pixels[i + 1], pixels[i + 2])
        };
        // above the plate, on the middle app: almost white; beside it: the tile's blue
        let app = at(68, 76);
        assert!(app.0 > 190 && app.1 > 200, "{app:?}");
        let beside = at(30, 70);
        assert!(beside.2 > beside.0, "blue tile: {beside:?}");
    }

    #[test]
    fn the_icon_file_lists_every_size_with_its_image_in_place() {
        let bytes = ico();
        assert_eq!(&bytes[0..6], &[0, 0, 1, 0, SIZES.len() as u8, 0]);
        let mut end = 0;
        for (i, size) in SIZES.iter().enumerate() {
            let entry = &bytes[6 + i * 16..6 + (i + 1) * 16];
            assert_eq!(entry[0] as usize, *size);
            let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let at = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
            let mask = size.div_ceil(32) * 4 * size;
            assert_eq!(len, 40 + size * size * 4 + mask);
            end = at + len;
        }
        assert_eq!(bytes.len(), end);
    }
}
