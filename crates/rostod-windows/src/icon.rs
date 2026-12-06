//! Rostod's icon: a dark tile with a white menu, shared by the tray, the
//! window and the Start-menu shortcut.

use std::path::Path;

use eframe::egui::Color32;

const SIZE: usize = 32;
const RADIUS: f32 = 7.0;
/// Edge samples per pixel, so the rounded corners are smooth when Windows
/// draws the tile larger than 32 px.
const SAMPLES: u32 = 4;

/// Dunbrec's tile colour, so the two icons read as one family.
const TILE: Color32 = Color32::from_rgb(22, 34, 44);

/// The menu's three bars, as (top, height) in pixels.
const BARS: [(usize, usize); 3] = [(8, 4), (14, 4), (20, 4)];
/// Where the bars start and end across the tile.
const BAR_LEFT: f32 = 7.0;
const BAR_RIGHT: f32 = 25.0;

/// Whether a point falls inside the tile's rounded square.
fn inside_tile(x: f32, y: f32) -> bool {
    let cx = x.clamp(RADIUS, SIZE as f32 - RADIUS);
    let cy = y.clamp(RADIUS, SIZE as f32 - RADIUS);
    ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() <= RADIUS
}

/// Whether a point falls inside one of the menu's bars.
fn inside_menu(x: f32, y: f32) -> bool {
    BARS.iter().any(|&(top, height)| {
        (BAR_LEFT..BAR_RIGHT).contains(&x) && (top as f32..(top + height) as f32).contains(&y)
    })
}

/// `from` mixed towards `to` by `t`.
fn mix(from: u8, to: u8, t: f32) -> u8 {
    (from as f32 + (to as f32 - from as f32) * t).round() as u8
}

/// The tile at 32 x 32, as RGBA bytes.
pub fn rgba() -> Vec<u8> {
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    let sample_count = (SAMPLES * SAMPLES) as f32;

    for y in 0..SIZE {
        for x in 0..SIZE {
            let (mut tile, mut menu) = (0.0_f32, 0.0_f32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let fx = x as f32 + (sx as f32 + 0.5) / SAMPLES as f32;
                    let fy = y as f32 + (sy as f32 + 0.5) / SAMPLES as f32;
                    if inside_tile(fx, fy) {
                        tile += 1.0;
                        if inside_menu(fx, fy) {
                            menu += 1.0;
                        }
                    }
                }
            }
            if tile == 0.0 {
                continue;
            }

            let covered = tile / sample_count;
            let white = menu / tile;
            let at = (y * SIZE + x) * 4;
            rgba[at] = mix(TILE.r(), 255, white);
            rgba[at + 1] = mix(TILE.g(), 255, white);
            rgba[at + 2] = mix(TILE.b(), 255, white);
            rgba[at + 3] = (covered * 255.0).round() as u8;
        }
    }

    rgba
}

/// A Windows icon file holding the tile, for shortcuts and the taskbar.
pub fn ico() -> Vec<u8> {
    let pixels = rgba();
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
    fn the_tile_is_white_behind_the_menu_and_dark_between_bars() {
        let pixels = rgba();
        assert_eq!(pixels.len(), SIZE * SIZE * 4);
        // The middle of the tile is inside the menu's middle bar.
        let middle = (SIZE / 2 * SIZE + SIZE / 2) * 4;
        assert_eq!(pixels[middle + 3], 255);
        assert_eq!(&pixels[middle..middle + 3], &[255, 255, 255]);
        // The row between the first two bars keeps the tile colour.
        let gap = (13 * SIZE + SIZE / 2) * 4;
        assert_eq!(&pixels[gap..gap + 3], &[22, 34, 44]);
    }

    #[test]
    fn the_icon_has_one_32px_image() {
        let bytes = ico();
        assert_eq!(&bytes[0..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(bytes[6], 32);
        assert_eq!(bytes[7], 32);
        assert_eq!(u32::from_le_bytes(bytes[14..18].try_into().unwrap()), 4264);
        assert_eq!(u32::from_le_bytes(bytes[18..22].try_into().unwrap()), 22);
        assert_eq!(bytes.len(), 22 + 4264);
    }
}
