//! "Liquid Glass" for the dock plate: the wallpaper seen through a rounded rect, almost sharp, bent inward within a
//! band at the rim like a lens, with a light specular edge that is brightest along the top.
//!
//! Ported from MacDock's `gfx::liquid_glass` (MIT, https://github.com/GodrezJr2/MacDock). It is pure CPU work on
//! premultiplied BGRA pixels, so it needs nothing from Win32 or the UI toolkit.

/// A premultiplied BGRA bitmap.
#[derive(Clone, Debug, PartialEq)]
pub struct Bgra {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl Bgra {
    pub fn new(w: u32, h: u32) -> Option<Bgra> {
        if w == 0 || h == 0 {
            return None;
        }
        Some(Bgra::blank(w, h))
    }

    /// A transparent bitmap of `w` x `h`, made at least one pixel each way.
    pub fn blank(w: u32, h: u32) -> Bgra {
        let (w, h) = (w.max(1), h.max(1));
        Bgra {
            w,
            h,
            data: vec![0; w as usize * h as usize * 4],
        }
    }

    /// The same pixels as RGBA, which is what a texture upload wants.
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut out = self.data.clone();
        for p in out.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        out
    }
}

/// Deterministic micro-grain (±1.45 levels): it hides banding in the gradients and gives the glass a little tooth.
fn grain(x: i32, y: i32) -> f32 {
    let mut h = (x as u32)
        .wrapping_mul(374761393)
        .wrapping_add((y as u32).wrapping_mul(668265263));
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    (((h ^ (h >> 16)) & 0xFF) as f32 / 127.5 - 1.0) * 1.45
}

/// The glass body for a rounded rect at device px (`x`, `y`, `w`, `h`, corner radius `r`), bent within `band` px
/// of the rim. `src` is the wallpaper in screen px with its top-left at screen px `src_at`; `origin` is the screen
/// position of device (0, 0), so the rect lands on the right part of the wallpaper. Returns the layer and the
/// device position it goes at.
pub fn liquid_glass(
    src: &Bgra,
    (x, y, w, h): (f32, f32, f32, f32),
    r: f32,
    band: f32,
    origin: (f32, f32),
    src_at: (f32, f32),
) -> Option<(Bgra, i32, i32)> {
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (pw, ph) = ((x + w).ceil() as i32 - x0, (y + h).ceil() as i32 - y0);
    if pw <= 0 || ph <= 0 || band <= 0.0 {
        return None;
    }
    let mut out = Bgra::new(pw as u32, ph as u32)?;
    let (sw, sh) = (src.w as i32, src.h as i32);
    let sd = &src.data;
    let (cx, cy, hx, hy) = (x + w / 2.0, y + h / 2.0, w / 2.0 - r, h / 2.0 - r);
    let od = &mut out.data;
    let px_at = |sx: i32, sy: i32| -> [f32; 4] {
        let i = ((sy.clamp(0, sh - 1) * sw + sx.clamp(0, sw - 1)) * 4) as usize;
        [
            sd[i] as f32,
            sd[i + 1] as f32,
            sd[i + 2] as f32,
            sd[i + 3] as f32,
        ]
    };
    // Well inside the rim the lens does nothing: those spans are a straight copy of the source.
    let inner = band.max(r);
    let ix0 = ((x + inner) - x0 as f32).ceil().max(0.0) as i32;
    let ix1 = ((x + w - inner) - x0 as f32).floor().min(pw as f32) as i32;
    let iy0 = (y + band - y0 as f32).ceil() as i32;
    let iy1 = (y + h - band - y0 as f32).floor() as i32;
    let offx = (origin.0 - src_at.0).round() as i32 + x0;
    let offy = (origin.1 - src_at.1).round() as i32 + y0;

    for j in 0..ph {
        let copy_row = j >= iy0 && j < iy1 && ix1 > ix0;
        if copy_row {
            for i in ix0..ix1 {
                let p = px_at(offx + i, offy + j);
                let g = grain(i, j);
                let d = ((j * pw + i) * 4) as usize;
                for k in 0..3 {
                    od[d + k] = (p[k] + g).clamp(0.0, 255.0) as u8;
                }
                od[d + 3] = p[3] as u8;
            }
        }
        // Straight top and bottom edges: a smooth cubic lens, a little colour dispersion and a Fresnel sheen.
        let band_row = !copy_row && ix1 > ix0 && (j < iy0 || j >= iy1);
        if band_row {
            let py = y0 as f32 + j as f32 + 0.5;
            let top = py - y < y + h - py;
            let depth = if top { py - y } else { y + h - py };
            let cov = (0.5 + depth).clamp(0.0, 1.0);
            if cov > 0.0 {
                let ny: f32 = if top { -1.0 } else { 1.0 };
                let e = (1.0 - depth / band).max(0.0);
                let curve = e * e * (3.0 - 2.0 * e);
                let pull = band * 0.92 * curve;
                let disp = 0.85 * curve;
                let scy_g = origin.1 + py - ny * pull - src_at.1 - 0.5;
                let sample_row = |scy: f32| -> (usize, usize, f32) {
                    let fy = scy.floor();
                    (
                        ((fy as i32).clamp(0, sh - 1) * sw) as usize * 4,
                        ((fy as i32 + 1).clamp(0, sh - 1) * sw) as usize * 4,
                        scy - fy,
                    )
                };
                let (rb0, rb1, tb) = sample_row(scy_g - ny * disp);
                let (rg0, rg1, tg) = sample_row(scy_g);
                let (rr0, rr1, tr) = sample_row(scy_g + ny * disp);
                // A crisp highlight on the top rim and a soft, dimmer bounce on the bottom one.
                let lit = if top { 1.0 } else { 0.42 };
                let s = (1.0 - depth / (band * 0.36)).max(0.0);
                let spec = s * s * s * lit * 165.0 + e * e * lit * 18.0;
                for i in ix0..ix1 {
                    let sx = (offx + i).clamp(0, sw - 1) as usize * 4;
                    let g = grain(i, j);
                    let o = ((j * pw + i) * 4) as usize;
                    // BGRA layout: 0 = B, 1 = G, 2 = R
                    let b_val =
                        sd[rb0 + sx] as f32 + (sd[rb1 + sx] as f32 - sd[rb0 + sx] as f32) * tb;
                    let g_val = sd[rg0 + sx + 1] as f32
                        + (sd[rg1 + sx + 1] as f32 - sd[rg0 + sx + 1] as f32) * tg;
                    let r_val = sd[rr0 + sx + 2] as f32
                        + (sd[rr1 + sx + 2] as f32 - sd[rr0 + sx + 2] as f32) * tr;
                    od[o] = ((b_val + spec + g).clamp(0.0, 255.0) * cov) as u8;
                    od[o + 1] = ((g_val + spec + g).clamp(0.0, 255.0) * cov) as u8;
                    od[o + 2] = ((r_val + spec + g).clamp(0.0, 255.0) * cov) as u8;
                    od[o + 3] = (255.0 * cov) as u8;
                }
            }
        }
        // The corners, and the sides where the band reaches the middle: per pixel, with the rounded rect's
        // signed distance and outward normal driving the lens.
        for i in 0..pw {
            if (copy_row || band_row) && i >= ix0 && i < ix1 {
                continue;
            }
            let (px, py) = (x0 as f32 + i as f32 + 0.5, y0 as f32 + j as f32 + 0.5);
            let (dx, dy) = (px - cx, py - cy);
            let (qx, qy) = (dx.abs() - hx, dy.abs() - hy);
            let (mx, my) = (qx.max(0.0), qy.max(0.0));
            let outer = (mx * mx + my * my).sqrt();
            let d = outer + qx.max(qy).min(0.0) - r;
            if d > 0.5 {
                continue;
            }
            let (mut nx, mut ny) = if outer > 0.0 {
                (mx / outer, my / outer)
            } else if qx > qy {
                (1.0, 0.0)
            } else {
                (0.0, 1.0)
            };
            nx *= dx.signum();
            ny *= dy.signum();
            let depth = -d;
            let e = (1.0 - depth / band).max(0.0);
            let curve = e * e * (3.0 - 2.0 * e);
            let pull = band * 0.92 * curve;
            let disp = 0.85 * curve;
            let bil = |scx: f32, scy: f32, ch: usize| -> f32 {
                let (fx, fy) = (scx.floor(), scy.floor());
                let (tx, ty) = (scx - fx, scy - fy);
                let (ix, iy) = (fx as i32, fy as i32);
                let (a, b, c, dd) = (
                    px_at(ix, iy)[ch],
                    px_at(ix + 1, iy)[ch],
                    px_at(ix, iy + 1)[ch],
                    px_at(ix + 1, iy + 1)[ch],
                );
                (a * (1.0 - tx) + b * tx) * (1.0 - ty) + (c * (1.0 - tx) + dd * tx) * ty
            };
            let scx = origin.0 + px - nx * pull - src_at.0 - 0.5;
            let scy = origin.1 + py - ny * pull - src_at.1 - 0.5;
            let col_b = bil(scx - nx * disp, scy - ny * disp, 0);
            let col_g = bil(scx, scy, 1);
            let col_r = bil(scx + nx * disp, scy + ny * disp, 2);
            // A crisp top-left specular and a gentle lower-right bounce.
            let top_lit = (0.35 + 0.65 * (-ny * 0.85 - nx * 0.15).max(0.0)).min(1.0);
            let bot_lit = 0.22 * (ny * 0.85 + nx * 0.15).max(0.0);
            let lit = (top_lit + bot_lit).min(1.0);
            let s = (1.0 - depth / (band * 0.36)).max(0.0);
            let spec = s * s * s * lit * 165.0 + e * e * lit * 18.0;
            let g = grain(i, j);
            let cov = (0.5 - d).clamp(0.0, 1.0); // anti-aliased edge
            let o = ((j * pw + i) * 4) as usize;
            od[o] = ((col_b + spec + g).clamp(0.0, 255.0) * cov) as u8;
            od[o + 1] = ((col_g + spec + g).clamp(0.0, 255.0) * cov) as u8;
            od[o + 2] = ((col_r + spec + g).clamp(0.0, 255.0) * cov) as u8;
            od[o + 3] = (255.0 * cov) as u8;
        }
    }
    Some((out, x0, y0))
}

/// A white veil over the glass that fades from `a0` at the top of the plate to `a1` at its foot. `top` and `h` are
/// the plate's top and height in the layer's own px. It is baked into the layer so no gradient is painted per frame.
pub fn white_wash(layer: &mut Bgra, top: f32, h: f32, a0: u8, a1: u8) {
    let w = layer.w as usize;
    for j in 0..layer.h as usize {
        let t = ((j as f32 + 0.5 - top) / h.max(1.0)).clamp(0.0, 1.0);
        let a = (a0 as f32 + (a1 as f32 - a0 as f32) * t) / 255.0;
        for i in 0..w {
            let o = (j * w + i) * 4;
            let cover = layer.data[o + 3] as f32 / 255.0;
            // premultiplied "white at a over the pixel", limited to the pixels the glass covers
            for k in 0..3 {
                let c = layer.data[o + k] as f32;
                layer.data[o + k] = (c + (255.0 * cover - c) * a).clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// A veil of colour (`b`, `g`, `r`, straight alpha `a`) over the glass, only where the layer has pixels. A dark one
/// makes light text readable on any wallpaper.
pub fn tint(layer: &mut Bgra, (b, g, r, a): (u8, u8, u8, u8)) {
    let k = a as f32 / 255.0;
    let veil = [b as f32, g as f32, r as f32];
    for px in layer.data.as_chunks_mut::<4>().0 {
        let cover = px[3] as f32 / 255.0;
        for c in 0..3 {
            let now = px[c] as f32;
            px[c] = (now + (veil[c] * cover - now) * k).clamp(0.0, 255.0) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: u32, h: u32, bgr: [u8; 3]) -> Bgra {
        let mut b = Bgra::new(w, h).unwrap();
        for p in b.data.as_chunks_mut::<4>().0 {
            p[..3].copy_from_slice(&bgr);
            p[3] = 255;
        }
        b
    }

    #[test]
    fn glass_covers_the_rect_and_leaves_the_corners_clear() {
        let src = flat(400, 200, [40, 90, 160]);
        let (g, x, y) = liquid_glass(
            &src,
            (20.0, 30.0, 300.0, 90.0),
            28.0,
            16.0,
            (0.0, 0.0),
            (0.0, 0.0),
        )
        .unwrap();
        assert_eq!((x, y, g.w, g.h), (20, 30, 300, 90));
        let at = |i: u32, j: u32| g.data[((j * g.w + i) * 4) as usize + 3];
        // the very corner is outside the rounded rect, the middle is solid
        assert_eq!(at(0, 0), 0);
        assert_eq!(at(150, 45), 255);
        // inside the plate the flat wallpaper comes through within the grain
        let mid = ((45 * g.w + 150) * 4) as usize;
        assert!((g.data[mid] as i32 - 40).abs() <= 2);
        assert!((g.data[mid + 2] as i32 - 160).abs() <= 2);
    }

    #[test]
    fn the_top_rim_is_lighter_than_the_body() {
        let src = flat(400, 200, [40, 90, 160]);
        let (g, ..) = liquid_glass(
            &src,
            (20.0, 30.0, 300.0, 90.0),
            28.0,
            16.0,
            (0.0, 0.0),
            (0.0, 0.0),
        )
        .unwrap();
        let blue = |j: u32| g.data[((j * g.w + 150) * 4) as usize] as i32;
        assert!(blue(1) > blue(45) + 40, "the rim should catch the light");
    }

    #[test]
    fn nothing_to_draw_for_an_empty_rect() {
        let src = flat(10, 10, [0, 0, 0]);
        assert!(liquid_glass(
            &src,
            (0.0, 0.0, 0.0, 5.0),
            2.0,
            16.0,
            (0.0, 0.0),
            (0.0, 0.0)
        )
        .is_none());
    }

    #[test]
    fn a_dark_tint_darkens_the_glass_and_leaves_clear_pixels_clear() {
        let mut layer = flat(4, 1, [200, 200, 200]);
        layer.data[3 * 4 + 3] = 0; // the last pixel has no glass
        layer.data[3 * 4..3 * 4 + 3].copy_from_slice(&[0, 0, 0]);
        tint(&mut layer, (0, 0, 0, 128));
        assert!(
            layer.data[0] < 110 && layer.data[0] > 90,
            "about half: {}",
            layer.data[0]
        );
        assert_eq!(layer.data[3], 255, "alpha is untouched");
        assert_eq!(&layer.data[12..16], &[0, 0, 0, 0]);
    }
}
