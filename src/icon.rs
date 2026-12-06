//! Rostod's icon: an accent tile with four white squares, shared by the tray,
//! the window and the Start-menu shortcut.

use std::path::Path;

use eframe::egui::Color32;

const SIZE: usize = 32;
const RADIUS: f32 = 7.0;

/// The tile at 32 x 32, as RGBA bytes.
pub(crate) fn rgba(accent: Color32) -> Vec<u8> {
    let mut rgba = vec![0u8; SIZE * SIZE * 4];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let cx = fx.clamp(RADIUS, SIZE as f32 - RADIUS);
            let cy = fy.clamp(RADIUS, SIZE as f32 - RADIUS);
            let distance = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            if distance <= RADIUS {
                let at = (y * SIZE + x) * 4;
                rgba[at] = accent.r();
                rgba[at + 1] = accent.g();
                rgba[at + 2] = accent.b();
                rgba[at + 3] = 255;
            }
        }
    }

    for (ox, oy) in [(9usize, 9usize), (19, 9), (9, 19), (19, 19)] {
        for y in oy..oy + 4 {
            for x in ox..ox + 4 {
                let at = (y * SIZE + x) * 4;
                rgba[at] = 255;
                rgba[at + 1] = 255;
                rgba[at + 2] = 255;
                rgba[at + 3] = 255;
            }
        }
    }

    rgba
}

/// A Windows icon file holding the tile, for shortcuts and the taskbar.
pub(crate) fn ico(accent: Color32) -> Vec<u8> {
    let pixels = rgba(accent);
    let mask_bytes = SIZE * 4; // 1 bit per pixel, each row padded to 4 bytes
    let image_bytes = 40 + SIZE * SIZE * 4 + mask_bytes;

    let mut ico = Vec::with_capacity(22 + image_bytes);
    // ICONDIR
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    // ICONDIRENTRY
    ico.push(SIZE as u8);
    ico.push(SIZE as u8);
    ico.push(0);
    ico.push(0);
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&(image_bytes as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    // BITMAPINFOHEADER; the height covers the colour and mask halves.
    ico.extend_from_slice(&40u32.to_le_bytes());
    ico.extend_from_slice(&(SIZE as i32).to_le_bytes());
    ico.extend_from_slice(&((SIZE * 2) as i32).to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&0u32.to_le_bytes());
    ico.extend_from_slice(&((SIZE * SIZE * 4) as u32).to_le_bytes());
    ico.extend_from_slice(&[0; 16]);

    // Colour data, bottom row first, as BGRA.
    for y in (0..SIZE).rev() {
        for x in 0..SIZE {
            let at = (y * SIZE + x) * 4;
            ico.extend_from_slice(&[pixels[at + 2], pixels[at + 1], pixels[at], pixels[at + 3]]);
        }
    }
    // AND mask: transparent pixels are handled by the alpha channel.
    ico.extend(std::iter::repeat_n(0u8, mask_bytes));

    ico
}

/// Write the tile as an icon file, creating its folder if needed.
pub(crate) fn write_ico(path: &Path, accent: Color32) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, ico(accent))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tile_is_square_and_opaque_in_the_middle() {
        let pixels = rgba(Color32::from_rgb(0x00, 0x78, 0xD4));
        assert_eq!(pixels.len(), SIZE * SIZE * 4);
        let middle = (SIZE / 2 * SIZE + SIZE / 2) * 4;
        assert_eq!(pixels[middle + 3], 255);
        assert_eq!(&pixels[middle..middle + 3], &[0x00, 0x78, 0xD4]);
    }

    #[test]
    fn the_icon_has_one_32px_image() {
        let bytes = ico(Color32::from_rgb(1, 2, 3));
        assert_eq!(&bytes[0..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(bytes[6], 32);
        assert_eq!(bytes[7], 32);
        assert_eq!(u32::from_le_bytes(bytes[14..18].try_into().unwrap()), 4264);
        assert_eq!(u32::from_le_bytes(bytes[18..22].try_into().unwrap()), 22);
        assert_eq!(bytes.len(), 22 + 4264);
    }
}
