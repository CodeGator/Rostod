//! Paints the dock into a premultiplied BGRA bitmap: the glass plate (see `glass`), a hairline outline and rim,
//! and the app icons. Pure CPU work with no window in it, so the layout and the picture can be tested.
//!
//! The look follows MacDock's dock (MIT, https://github.com/GodrezJr2/MacDock).

use crate::glass::{self, Bgra};
use crate::icons::Pixels;

/// Layout, in points (device-independent px; multiplied by the monitor's scale).
pub const ICON: f32 = 48.0;
pub const GAP: f32 = 8.0;
pub const PAD: f32 = 10.0;
pub const RADIUS: f32 = 24.0;
/// Room around the plate inside the window, so the rim is not cut off.
pub const SIDE: f32 = 10.0;
/// Headroom above the plate: a magnified icon rises out of it (the icon grows by (MAGNIFY - 1) x ICON, less the
/// PAD it already has above it, plus the lift).
pub const TOP: f32 = 72.0;
pub const BOTTOM: f32 = 6.0;
/// The room under the icons, inside the plate, for the name of the page being shown (on top of the padding).
pub const CAPTION: f32 = 14.0;
/// The lens band at the plate's rim.
pub const BAND: f32 = 16.0;

/// How big the icon under the pointer gets, relative to rest. MacDock's default.
pub const MAGNIFY: f32 = 1.75;
/// How far the magnification reaches either side of the pointer, in icon widths.
pub const REACH: f32 = 2.9;
/// How far the icon under the pointer rises, in points, on top of its magnification.
pub const LIFT: f32 = 2.8;

/// The dock's fixed geometry, in device px of the dock window. It is sized for a fully magnified dock, so the
/// window never has to change while the pointer moves; what is drawn inside it does (see `Frame`).
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub scale: f32,
    pub count: usize,
    pub w: i32,
    pub h: i32,
    /// Icon edge length at rest, the gap between icons, the plate's padding and its corner radius.
    pub icon: f32,
    pub gap: f32,
    /// Extra room after the item `divider_after`, where the divider goes; 0 with no divider.
    pub divider: f32,
    /// The item the divider follows, if there is one.
    pub divider_after: Option<usize>,
    pub pad: f32,
    /// The extra room the plate has under (or, at the top of the screen, below) the icons for the page's name.
    pub caption: f32,
    pub radius: f32,
    /// The plate's top and height; it is as tall at any magnification.
    pub plate_y: f32,
    /// The dock hangs from the top of the screen: the plate is at the top of the window and icons grow downward.
    pub flip: bool,
    pub plate_h: f32,
    /// Where each icon's centre is when none is magnified. The pointer is measured against these, so a
    /// magnified neighbour moving things aside does not feed back into what is magnified.
    pub rest_centres: Vec<f32>,
}

impl Layout {
    /// `count` icons, the first being the launcher, which has a divider after it.
    pub fn new(count: usize, scale: f32) -> Layout {
        Layout::with_divider(count, scale, Some(0))
    }

    /// `count` icons with the divider after item `divider_after` (none if it is the last, or `None`).
    pub fn with_divider(count: usize, scale: f32, divider_after: Option<usize>) -> Layout {
        let divider_after = divider_after.filter(|&i| i + 1 < count);
        let s = if scale > 0.1 { scale } else { 1.0 };
        let (icon, gap, pad) = ((ICON * s).round(), GAP * s, PAD * s);
        let (divider, rest_w, w) = widths(count, s, divider_after.is_some());
        let first = (w - rest_w) / 2.0 + pad;
        Layout {
            scale: s,
            count,
            w: w as i32,
            h: ((TOP + PAD * 2.0 + ICON + CAPTION + BOTTOM) * s).ceil() as i32,
            icon,
            gap,
            divider,
            divider_after,
            pad,
            caption: CAPTION * s,
            radius: RADIUS * s,
            plate_y: TOP * s,
            flip: false,
            plate_h: (ICON + PAD * 2.0 + CAPTION) * s,
            rest_centres: (0..count)
                .map(|i| {
                    let after_divider = match divider_after {
                        Some(d) if i > d => divider,
                        _ => 0.0,
                    };
                    first + i as f32 * (icon + gap) + after_divider + icon / 2.0
                })
                .collect(),
        }
    }

    /// The most icons, besides the `fixed` ones, that fit a window no wider than `avail` px at `scale`, with the
    /// divider after item `divider_after`. At least 1.
    pub fn capacity(fixed: usize, scale: f32, avail: i32, divider_after: Option<usize>) -> usize {
        let s = if scale > 0.1 { scale } else { 1.0 };
        (1..=512)
            .take_while(|&n| {
                let count = fixed + n;
                // As `with_divider` has it, without making a whole layout for each count tried.
                let divider = divider_after.is_some_and(|i| i + 1 < count);
                widths(count, s, divider).2 as i32 <= avail
            })
            .last()
            .unwrap_or(1)
    }

    /// The same layout for a dock at the top of the screen (`flip`) or the bottom. At the top the plate is at the
    /// top of the window, with the headroom below it, since magnified icons grow downward.
    pub fn flipped(mut self, flip: bool) -> Layout {
        self.flip = flip;
        if flip {
            self.plate_y = BOTTOM * self.scale;
        }
        self
    }

    /// Whether window y `y` is in the strip where the pointer counts as being on the dock.
    pub fn in_zone(&self, y: f32) -> bool {
        if self.flip {
            y >= 0.0 && y <= self.plate_y + self.plate_h + (TOP - BOTTOM) * self.scale
        } else {
            y >= self.plate_y && y <= self.h as f32
        }
    }

    /// How big each icon wants to be with the pointer at window x `pointer` (`None`: away from the dock): the
    /// one it is on grows the most, and its neighbours less, falling off along a cosine.
    pub fn magnification(&self, pointer: Option<f32>) -> Vec<f32> {
        let reach = REACH * self.icon;
        self.rest_centres
            .iter()
            .map(|centre| match pointer {
                Some(x) if (x - centre).abs() < reach => {
                    1.0 + (MAGNIFY - 1.0)
                        * ((std::f32::consts::PI * (x - centre).abs() / reach).cos() + 1.0)
                        / 2.0
                }
                _ => 1.0,
            })
            .collect()
    }

    /// Where everything is for icons at these sizes (relative to rest): the plate widens to fit and stays centred,
    /// the icons sit side by side along its foot.
    pub fn frame(&self, scales: &[f32]) -> Frame {
        let scale_of = |i: usize| scales.get(i).copied().unwrap_or(1.0);
        let content: f32 = (0..self.count)
            .map(|i| self.icon * scale_of(i))
            .sum::<f32>()
            + self.count.saturating_sub(1) as f32 * self.gap;
        // The divider's room is in the row of icons (below), so it is in the plate: without it the last icon
        // would run into the plate's right padding.
        let plate_w = content + self.divider + self.pad * 2.0;
        let plate_x = (self.w as f32 - plate_w) / 2.0;
        // the edge the icons are lined up on: their bottoms at the bottom of the screen, their tops at the top
        let foot = if self.flip {
            self.plate_y + self.pad
        } else {
            self.plate_y + self.plate_h - self.pad - self.caption
        };
        let mut x = plate_x + self.pad;
        let mut divider_x = None;
        let icons = (0..self.count)
            .map(|i| {
                let size = self.icon * scale_of(i);
                let at = IconSpot { x, foot, size };
                x += size + self.gap;
                if self.divider_after == Some(i) {
                    divider_x = Some(x - self.gap / 2.0 + self.divider / 2.0);
                    x += self.divider;
                }
                at
            })
            .collect();
        Frame {
            plate: (plate_x, self.plate_y, plate_w, self.plate_h),
            icons,
            divider_x,
        }
    }
}

/// What a row of `count` icons at scale `s` takes across: the divider's room (0 with no divider), the width at rest, and the
/// window's width, which has room for the plate at its widest with the icons magnified.
fn widths(count: usize, s: f32, divider: bool) -> (f32, f32, f32) {
    let n = count.max(1) as f32;
    let (icon, gap, pad) = ((ICON * s).round(), GAP * s, PAD * s);
    let divider = if divider { gap + 1.0 } else { 0.0 };
    let rest_w = n * icon + (n - 1.0) * gap + divider + pad * 2.0;
    // at most this many icons are enlarged at once, so the plate never grows by more than that
    let reach = ((2.0 * REACH * icon / (icon + gap)).floor() + 1.0).min(n);
    let w = (rest_w + reach * (MAGNIFY - 1.0) * icon + SIDE * 2.0 * s).ceil();
    (divider, rest_w, w)
}

/// One icon's place: left edge, the y of the edge it is lined up on (`foot`: its bottom, or its top in a dock
/// at the top of the screen) and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconSpot {
    pub x: f32,
    pub foot: f32,
    pub size: f32,
}

/// One frame's geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub plate: (f32, f32, f32, f32),
    pub icons: Vec<IconSpot>,
    /// Where the divider after the launcher is, across.
    pub divider_x: Option<f32>,
}

impl Frame {
    /// The icon the pointer is on, if it is on the dock at all: inside the plate across, and anywhere from the
    /// top of the tallest icon down to the window's foot. Halfway into the gaps either side counts.
    pub fn icon_at(&self, layout: &Layout, (x, y): (f32, f32)) -> Option<usize> {
        let (px, _, pw, _) = self.plate;
        let tallest = self
            .icons
            .iter()
            .map(|i| i.size)
            .fold(layout.icon, f32::max);
        let out = if layout.flip {
            let bottom = layout.plate_y + layout.pad + tallest + 6.0;
            y < 0.0 || y > bottom
        } else {
            let top = layout.plate_y + layout.plate_h - layout.pad - layout.caption - tallest - 6.0;
            y < top || y > layout.h as f32
        };
        if x < px || x > px + pw || out {
            return None;
        }
        self.icons
            .iter()
            .position(|i| x >= i.x - layout.gap / 2.0 && x < i.x + i.size + layout.gap / 2.0)
    }
}

/// `src` over the BGRA pixel at `o`, both premultiplied.
fn over(data: &mut [u8], o: usize, src: [f32; 4]) {
    let inv = 1.0 - src[3] / 255.0;
    for k in 0..4 {
        data[o + k] = (src[k] + data[o + k] as f32 * inv).clamp(0.0, 255.0) as u8;
    }
}

/// Signed distance from (`px`, `py`) to the rounded rect (`x`, `y`, `w`, `h`, corner `r`): negative inside.
pub(crate) fn sdf((x, y, w, h): (f32, f32, f32, f32), r: f32, px: f32, py: f32) -> f32 {
    let (qx, qy) = (
        (px - (x + w / 2.0)).abs() - (w / 2.0 - r),
        (py - (y + h / 2.0)).abs() - (h / 2.0 - r),
    );
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

/// Fill a rounded rect with a flat colour (b, g, r, a, straight alpha).
pub(crate) fn fill_rrect(
    img: &mut Bgra,
    rect: (f32, f32, f32, f32),
    r: f32,
    (b, g, rd, a): (u8, u8, u8, u8),
) {
    let (x0, y0) = (
        (rect.0.floor() as i32 - 1).max(0),
        (rect.1.floor() as i32 - 1).max(0),
    );
    let (x1, y1) = (
        ((rect.0 + rect.2).ceil() as i32 + 1).min(img.w as i32),
        ((rect.1 + rect.3).ceil() as i32 + 1).min(img.h as i32),
    );
    for j in y0..y1 {
        for i in x0..x1 {
            let d = sdf(rect, r, i as f32 + 0.5, j as f32 + 0.5);
            let cov = (0.5 - d).clamp(0.0, 1.0) * a as f32 / 255.0;
            if cov > 0.0 {
                let o = (j as usize * img.w as usize + i as usize) * 4;
                over(
                    &mut img.data,
                    o,
                    [b as f32 * cov, g as f32 * cov, rd as f32 * cov, 255.0 * cov],
                );
            }
        }
    }
}

/// A 1 px line along the plate's edge, `inset` px inside it, white or black; `alpha(t)` gives its opacity from
/// the plate's top (0) to its foot (1).
pub(crate) fn stroke_rrect(
    img: &mut Bgra,
    rect: (f32, f32, f32, f32),
    r: f32,
    inset: f32,
    white: bool,
    alpha: impl Fn(f32) -> f32,
) {
    let (x0, y0) = (
        (rect.0.floor() as i32 - 2).max(0),
        (rect.1.floor() as i32 - 2).max(0),
    );
    let (x1, y1) = (
        ((rect.0 + rect.2).ceil() as i32 + 2).min(img.w as i32),
        ((rect.1 + rect.3).ceil() as i32 + 2).min(img.h as i32),
    );
    let c = if white { 255.0 } else { 0.0 };
    for j in y0..y1 {
        for i in x0..x1 {
            let (px, py) = (i as f32 + 0.5, j as f32 + 0.5);
            let d = sdf(rect, r, px, py);
            let line = (1.0 - (d + inset).abs()).clamp(0.0, 1.0);
            if line > 0.0 {
                let t = ((py - rect.1) / rect.3).clamp(0.0, 1.0);
                let a = line * alpha(t).clamp(0.0, 1.0);
                let o = (j as usize * img.w as usize + i as usize) * 4;
                over(&mut img.data, o, [c * a, c * a, c * a, 255.0 * a]);
            }
        }
    }
}

/// `src` (premultiplied BGRA, such as rendered text) over `img` with its top-left at (`x`, `y`), scaled by the
/// share `opacity`.
pub(crate) fn blit_over(img: &mut Bgra, src: &Bgra, x: i32, y: i32, opacity: f32) {
    for j in 0..src.h as i32 {
        let dy = y + j;
        if dy < 0 || dy >= img.h as i32 {
            continue;
        }
        for i in 0..src.w as i32 {
            let dx = x + i;
            if dx < 0 || dx >= img.w as i32 {
                continue;
            }
            let s = ((j * src.w as i32 + i) * 4) as usize;
            if src.data[s + 3] == 0 {
                continue;
            }
            let px = [
                src.data[s] as f32 * opacity,
                src.data[s + 1] as f32 * opacity,
                src.data[s + 2] as f32 * opacity,
                src.data[s + 3] as f32 * opacity,
            ];
            over(
                &mut img.data,
                (dy as usize * img.w as usize + dx as usize) * 4,
                px,
            );
        }
    }
}

/// An icon (premultiplied RGBA) scaled with a bilinear filter into the `size` x `size` square whose top-left is at
/// (`x`, `y`); the position and size are fractions of a px, so a growing icon moves smoothly.
pub(crate) fn draw_icon(img: &mut Bgra, icon: &Pixels, x: f32, y: f32, size: f32) {
    draw_icon_clipped(img, icon, x, y, size, 1.0, (0, i32::MAX));
}

/// `draw_icon` at `opacity`, and only the part between window x `clip.0` and `clip.1`.
pub(crate) fn draw_icon_clipped(
    img: &mut Bgra,
    icon: &Pixels,
    x: f32,
    y: f32,
    size: f32,
    opacity: f32,
    clip: (i32, i32),
) {
    // An icon with no pixels, or fewer than it says, has nothing to draw (and a panic here ends the program).
    let wanted = (icon.w as usize)
        .saturating_mul(icon.h as usize)
        .saturating_mul(4);
    if size < 1.0 || icon.w == 0 || icon.h == 0 || icon.rgba.len() < wanted {
        return;
    }
    let (iw, ih) = (icon.w as i32, icon.h as i32);
    let at = |sx: i32, sy: i32| -> [f32; 4] {
        let i = ((sy.clamp(0, ih - 1) * iw + sx.clamp(0, iw - 1)) * 4) as usize;
        [
            icon.rgba[i] as f32,
            icon.rgba[i + 1] as f32,
            icon.rgba[i + 2] as f32,
            icon.rgba[i + 3] as f32,
        ]
    };
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (x1, y1) = ((x + size).ceil() as i32, (y + size).ceil() as i32);
    for dy in y0.max(0)..y1.min(img.h as i32) {
        let sy = (dy as f32 + 0.5 - y) * ih as f32 / size - 0.5;
        let (fy, ty) = (sy.floor(), sy - sy.floor());
        for dx in x0.max(clip.0.max(0))..x1.min(img.w as i32).min(clip.1) {
            let sx = (dx as f32 + 0.5 - x) * iw as f32 / size - 0.5;
            let (fx, tx) = (sx.floor(), sx - sx.floor());
            let (a, b) = (at(fx as i32, fy as i32), at(fx as i32 + 1, fy as i32));
            let (c, d) = (
                at(fx as i32, fy as i32 + 1),
                at(fx as i32 + 1, fy as i32 + 1),
            );
            let mut px = [0.0f32; 4];
            for k in 0..4 {
                px[k] = (a[k] * (1.0 - tx) + b[k] * tx) * (1.0 - ty)
                    + (c[k] * (1.0 - tx) + d[k] * tx) * ty;
            }
            // RGBA in, BGRA out
            let o = (dy as usize * img.w as usize + dx as usize) * 4;
            over(
                &mut img.data,
                o,
                [
                    px[2] * opacity,
                    px[1] * opacity,
                    px[0] * opacity,
                    px[3] * opacity,
                ],
            );
        }
    }
}

/// The launcher's picture: a dark glass tile with a 3 x 3 grid of dots, drawn here so it is sharp at any size
/// (premultiplied RGBA, 128 px).
pub fn launcher_icon() -> Pixels {
    tile(|px, py, n| {
        let step = n * 0.2;
        let (gx, gy) = ((px - n / 2.0) / step + 1.0, (py - n / 2.0) / step + 1.0);
        let (cx, cy) = (gx.round().clamp(0.0, 2.0), gy.round().clamp(0.0, 2.0));
        let d = (((gx - cx) * step).powi(2) + ((gy - cy) * step).powi(2)).sqrt();
        (0.5 - (d - n * 0.065)).clamp(0.0, 1.0)
    })
}

/// The dock menu's button: the same tile with a row of three dots.
pub fn menu_icon() -> Pixels {
    tile(|px, py, n| {
        let step = n * 0.2;
        let gx = ((px - n / 2.0) / step + 1.0).round().clamp(0.0, 2.0);
        let d = (((px - n / 2.0) - (gx - 1.0) * step).powi(2) + (py - n / 2.0).powi(2)).sqrt();
        (0.5 - (d - n * 0.065)).clamp(0.0, 1.0)
    })
}

/// A tile with a chevron, pointing left or right.
pub fn arrow_icon(left: bool) -> Pixels {
    tile(move |px, py, n| {
        let (tip, back) = if left { (0.4, 0.6) } else { (0.6, 0.4) };
        let (tx, bx) = (tip * n, back * n);
        let (top, mid, bottom) = (0.3 * n, 0.5 * n, 0.7 * n);
        let d = segment_distance((px, py), (bx, top), (tx, mid)).min(segment_distance(
            (px, py),
            (tx, mid),
            (bx, bottom),
        ));
        (0.5 - (d - n * 0.04)).clamp(0.0, 1.0)
    })
}

/// The distance from `p` to the segment `a`-`b`.
fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (abx, aby) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * abx + (p.1 - a.1) * aby) / (abx * abx + aby * aby)).clamp(0.0, 1.0);
    ((p.0 - (a.0 + t * abx)).powi(2) + (p.1 - (a.1 + t * aby)).powi(2)).sqrt()
}

/// A dark glass tile (premultiplied RGBA, 128 px) with white marks where `dot(x, y, size)` says so, from 0 to 1.
fn tile(dot: impl Fn(f32, f32, f32) -> f32) -> Pixels {
    const N: u32 = 128;
    let n = N as f32;
    let tile = (0.0, 0.0, n, n);
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    for j in 0..N {
        for i in 0..N {
            let (px, py) = (i as f32 + 0.5, j as f32 + 0.5);
            let cover = (0.5 - sdf(tile, n * 0.23, px, py)).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            // top to bottom: a slate that darkens, with a lighter rim along the top
            let t = py / n;
            let mut c = [
                86.0 - 44.0 * t,  // R
                96.0 - 46.0 * t,  // G
                122.0 - 50.0 * t, // B
            ];
            let rim = (1.0 - (py / (n * 0.16)).min(1.0)) * 0.5;
            for v in &mut c {
                *v += (255.0 - *v) * rim * 0.35;
            }
            let dot = dot(px, py, n);
            for v in &mut c {
                *v += (255.0 - *v) * dot;
            }
            let o = ((j * N + i) * 4) as usize;
            for k in 0..3 {
                rgba[o + k] = (c[k] * cover).clamp(0.0, 255.0) as u8;
            }
            rgba[o + 3] = (255.0 * cover) as u8;
        }
    }
    Pixels { w: N, h: N, rgba }
}

/// The plate alone: glass (or a plain slab without a wallpaper), outline and rim. `wall` is the desktop behind
/// the window, the window's size and place.
pub fn render_plate(layout: &Layout, frame: &Frame, wall: Option<&Bgra>) -> Option<Bgra> {
    let mut img = Bgra::new(layout.w.max(1) as u32, layout.h.max(1) as u32)?;
    let plate = frame.plate;
    let glass = wall.and_then(|wall| {
        glass::liquid_glass(
            wall,
            plate,
            layout.radius,
            BAND * layout.scale,
            (0.0, 0.0),
            (0.0, 0.0),
        )
    });
    match glass {
        Some((mut layer, gx, gy)) => {
            // A faint white veil, a little stronger at the top.
            glass::white_wash(&mut layer, plate.1 - gy as f32, plate.3, 0x14, 0x06);
            for j in 0..layer.h as i32 {
                for i in 0..layer.w as i32 {
                    let (dx, dy) = (gx + i, gy + j);
                    if dx < 0 || dy < 0 || dx >= img.w as i32 || dy >= img.h as i32 {
                        continue;
                    }
                    let s = ((j * layer.w as i32 + i) * 4) as usize;
                    let d = (dy as usize * img.w as usize + dx as usize) * 4;
                    img.data[d..d + 4].copy_from_slice(&layer.data[s..s + 4]);
                }
            }
        }
        None => fill_rrect(&mut img, plate, layout.radius, (44, 40, 40, 200)),
    }
    // A faint dark outline for separation, and a thin light rim just inside it, brightest along the top.
    stroke_rrect(&mut img, plate, layout.radius, 0.0, false, |_| {
        0x38 as f32 / 255.0
    });
    stroke_rrect(&mut img, plate, layout.radius, 1.0, true, |t| {
        (0x66 as f32 + (0x14 as f32 - 0x66 as f32) * t) / 255.0
    });
    Some(img)
}

/// A soft white glow behind an icon, strongest at its centre, fading out at `radius`.
fn glow(img: &mut Bgra, (cx, cy): (f32, f32), radius: f32, alpha: f32) {
    let (x0, y0) = (
        (cx - radius).floor().max(0.0) as i32,
        (cy - radius).floor().max(0.0) as i32,
    );
    let (x1, y1) = (
        ((cx + radius).ceil() as i32).min(img.w as i32),
        ((cy + radius).ceil() as i32).min(img.h as i32),
    );
    for j in y0..y1 {
        for i in x0..x1 {
            let d = ((i as f32 + 0.5 - cx).powi(2) + (j as f32 + 0.5 - cy).powi(2)).sqrt() / radius;
            if d < 1.0 {
                let a = alpha * (1.0 - d);
                let o = (j as usize * img.w as usize + i as usize) * 4;
                over(
                    &mut img.data,
                    o,
                    [255.0 * a, 255.0 * a, 255.0 * a, 255.0 * a],
                );
            }
        }
    }
}

/// The name of the page being shown, small, centred under the icons (above them, from the screen's top edge, the
/// plate's far side) in the room the plate keeps for it. `fade` (1 at rest, 0 when an icon is raised towards it) lets
/// it give way to a magnified icon.
pub fn draw_caption(img: &mut Bgra, layout: &Layout, frame: &Frame, text: &Bgra, fade: f32) {
    if fade < 0.03 {
        return;
    }
    let (px, py, pw, ph) = frame.plate;
    // the text bitmap has a 2 px margin of its own
    let (tw, th) = (text.w as f32 - 4.0, text.h as f32 - 4.0);
    // the strip between the icons and the plate's edge
    let zone = layout.pad + layout.caption;
    let x = px + (pw - tw) / 2.0;
    let y = py + ph - zone + (zone - th) / 2.0;
    blit_over(img, text, x as i32 - 2, y as i32 - 2, 0.78 * fade);
}

/// The name label over the icon the pointer is on: a dark pill with the name in it, just clear of the icon (below it
/// in a dock at the top), fading with the icon's glow. `labels` line up with `frame.icons`.
pub fn draw_labels(
    img: &mut Bgra,
    layout: &Layout,
    frame: &Frame,
    labels: &[Option<&Bgra>],
    glows: &[f32],
) {
    let s = layout.scale;
    for (i, spot) in frame.icons.iter().enumerate() {
        let g = glows.get(i).copied().unwrap_or(0.0);
        let Some(Some(text)) = labels.get(i) else {
            continue;
        };
        if g < 0.03 {
            continue;
        }
        let (padx, pady) = (11.0 * s, 4.0 * s);
        // the text bitmap has a 2 px margin of its own
        let (tw, th) = (text.w as f32 - 4.0, text.h as f32 - 4.0);
        let (pw, ph) = (tw + padx * 2.0, th + pady * 2.0);
        let lift = LIFT * s * g;
        let gap = 8.0 * s;
        let y = if layout.flip {
            spot.foot + spot.size + lift + gap
        } else {
            spot.foot - spot.size - lift - gap - ph
        };
        let x = (spot.x + spot.size / 2.0 - pw / 2.0)
            .clamp(4.0 * s, (img.w as f32 - pw - 4.0 * s).max(4.0 * s));
        let y = y.clamp(0.0, (img.h as f32 - ph).max(0.0));
        let rect = (x, y, pw, ph);
        let a = |v: f32| (v * g).round().clamp(0.0, 255.0) as u8;
        fill_rrect(img, rect, ph / 2.0, (22, 20, 20, a(0xDC as f32)));
        stroke_rrect(img, rect, ph / 2.0, 0.0, true, move |_| {
            0x46 as f32 * g / 255.0
        });
        blit_over(img, text, (x + padx) as i32 - 2, (y + pady) as i32 - 2, g);
    }
}

/// The dock as it is while it hides or comes back (`reveal`: 0 hidden, 1 shown): the picture slid toward the
/// screen's edge, with a handle (a small glass pill at the edge, in the middle) fading in as it goes. The window
/// stays where it is; only what is painted in it moves, and what slides past the window's edge is cut off.
pub fn hiding(img: &Bgra, layout: &Layout, reveal: f32) -> Bgra {
    let reveal = reveal.clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - reveal).powi(3);
    // An image with no size has nothing to slide.
    let Some(mut out) = Bgra::new(img.w, img.h) else {
        return img.clone();
    };
    // far enough that the plate and the icons rising out of it are all gone when hidden
    let travel = (layout.h as f32 - layout.plate_y).max(layout.plate_y + layout.plate_h);
    let shift = ((1.0 - eased) * travel).round() as i32;
    let shift = if layout.flip { -shift } else { shift };
    let row = img.w as usize * 4;
    for y in 0..img.h as i32 {
        let from = y - shift;
        if from < 0 || from >= img.h as i32 {
            continue;
        }
        let (d, s) = (y as usize * row, from as usize * row);
        out.data[d..d + row].copy_from_slice(&img.data[s..s + row]);
    }
    let a = (1.0 - reveal).clamp(0.0, 1.0);
    if a > 0.01 {
        handle(&mut out, layout, a);
    }
    out
}

/// The handle's rectangle in the window: a pill in the middle, at the screen's edge.
pub fn handle_rect(layout: &Layout) -> (f32, f32, f32, f32) {
    let (w, h) = (layout.scale * 132.0, layout.scale * 8.0);
    let y = if layout.flip {
        layout.scale * 4.0
    } else {
        layout.h as f32 - h - layout.scale * 4.0
    };
    ((layout.w as f32 - w) / 2.0, y, w, h)
}

/// Draw the handle at opacity `a`: a frosted pill with a bright rim along its top and a soft halo.
fn handle(img: &mut Bgra, layout: &Layout, a: f32) {
    let rect = handle_rect(layout);
    let (x, y, w, h) = rect;
    let al = |v: f32| (v * a).round().clamp(0.0, 255.0) as u8;
    // a faint halo, so it reads on a bright wallpaper and on a dark one
    fill_rrect(
        img,
        (x - 3.0, y - 3.0, w + 6.0, h + 6.0),
        h / 2.0 + 3.0,
        (0, 0, 0, al(0x30 as f32)),
    );
    fill_rrect(img, rect, h / 2.0, (255, 255, 255, al(0x9C as f32)));
    fill_rrect(
        img,
        (x + h / 2.0, y + 1.0, w - h, (h / 2.0 - 1.0).max(1.0)),
        h / 4.0,
        (255, 255, 255, al(0x5A as f32)),
    );
    stroke_rrect(img, rect, h / 2.0, 0.0, false, move |_| {
        0x58 as f32 * a / 255.0
    });
}

/// One frame: the plate with the icons on it. `icons`, `glows` line up with `frame.icons`; a glow of 1 is the
/// icon the pointer is on, which also rises by `LIFT`. Icons are bottom-aligned, so a big one grows upward out of
/// the plate.
pub fn compose(
    layout: &Layout,
    frame: &Frame,
    plate: &Bgra,
    icons: &[Option<&Pixels>],
    glows: &[f32],
) -> Bgra {
    compose_with(layout, frame, plate, icons, glows, &[], (0, i32::MAX))
}

/// `compose` with each icon at an opacity (`fades`, 1 where missing) and drawn only between window x `clip.0` and
/// `clip.1`, for icons sliding in along the row.
pub fn compose_with(
    layout: &Layout,
    frame: &Frame,
    plate: &Bgra,
    icons: &[Option<&Pixels>],
    glows: &[f32],
    fades: &[f32],
    clip: (i32, i32),
) -> Bgra {
    let mut img = plate.clone();
    if let Some(x) = frame.divider_x {
        let h = layout.icon * 0.7;
        let top = if layout.flip {
            layout.plate_y + layout.pad + layout.icon * 0.15
        } else {
            layout.plate_y + layout.plate_h - layout.pad - layout.caption - layout.icon * 0.85
        };
        fill_rrect(
            &mut img,
            (
                x - layout.scale.max(1.0) / 2.0,
                top,
                layout.scale.max(1.0),
                h,
            ),
            0.5,
            (255, 255, 255, 0x50),
        );
    }
    for (i, (spot, icon)) in frame.icons.iter().zip(icons).enumerate() {
        let g = glows.get(i).copied().unwrap_or(0.0);
        let lift = LIFT * layout.scale * g;
        let y = if layout.flip {
            spot.foot + lift
        } else {
            spot.foot - spot.size - lift
        };
        if g > 0.01 {
            glow(
                &mut img,
                (spot.x + spot.size / 2.0, y + spot.size / 2.0),
                spot.size * 0.72,
                g * 0x36 as f32 / 255.0,
            );
        }
        match icon {
            Some(icon) => {
                let fade = fades.get(i).copied().unwrap_or(1.0);
                // only icons that are fading in are held between the arrows
                let clip = if fade < 1.0 { clip } else { (0, i32::MAX) };
                draw_icon_clipped(&mut img, icon, spot.x, y, spot.size, fade, clip);
            }
            None => fill_rrect(
                &mut img,
                (spot.x + 4.0, y + 4.0, spot.size - 8.0, spot.size - 8.0),
                10.0 * layout.scale,
                (255, 255, 255, 40),
            ),
        }
    }
    img
}

/// A small dot at the foot of each icon whose app is running. `running` is by icon, as `frame.icons` is.
pub fn draw_running(
    img: &mut Bgra,
    layout: &Layout,
    frame: &Frame,
    running: &[bool],
    glows: &[f32],
    fades: &[f32],
) {
    let s = layout.scale;
    let radius = 2.0 * s;
    for (i, spot) in frame.icons.iter().enumerate() {
        if !running.get(i).copied().unwrap_or(false) {
            continue;
        }
        let fade = fades.get(i).copied().unwrap_or(1.0);
        if fade < 0.03 {
            continue;
        }
        // Where the icon's foot is: fixed when the icons rise from it, following the icon when they hang down.
        let g = glows.get(i).copied().unwrap_or(0.0);
        let y = if layout.flip {
            spot.foot + spot.size + LIFT * s * g + 2.5 * s
        } else {
            spot.foot + 2.5 * s
        };
        let alpha = (0xE0 as f32 * fade) as u8;
        fill_rrect(
            img,
            (
                spot.x + spot.size / 2.0 - radius,
                y,
                radius * 2.0,
                radius * 2.0,
            ),
            radius,
            (255, 255, 255, alpha),
        );
    }
}

/// The whole dock at rest.
pub fn render(layout: &Layout, wall: Option<&Bgra>, icons: &[Option<&Pixels>]) -> Option<Bgra> {
    let frame = layout.frame(&[]);
    let plate = render_plate(layout, &frame, wall)?;
    Some(compose(layout, &frame, &plate, icons, &[]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wallpaper(w: u32, h: u32) -> Bgra {
        let mut b = Bgra::new(w, h).unwrap();
        for p in b.data.as_chunks_mut::<4>().0 {
            *p = [60, 120, 180, 255];
        }
        b
    }

    fn red_icon() -> Pixels {
        Pixels {
            w: 64,
            h: 64,
            rgba: [255, 0, 0, 255].repeat(64 * 64),
        }
    }

    #[test]
    fn the_window_grows_with_the_icons_and_the_scale() {
        let one = Layout::new(1, 1.0);
        let ten = Layout::new(10, 1.0);
        assert!(ten.w > one.w);
        assert_eq!(ten.rest_centres.len(), 10);
        // icons are spaced one icon and a gap apart (more after the launcher), and the row is centred in the window
        assert_eq!(ten.rest_centres[2] - ten.rest_centres[1], ICON + GAP);
        assert_eq!(
            ten.rest_centres[1] - ten.rest_centres[0],
            ICON + GAP + ten.divider
        );
        let mid = (ten.rest_centres[0] + ten.rest_centres[9]) / 2.0;
        assert!((mid - ten.w as f32 / 2.0).abs() < 1.0);
        assert!(Layout::new(10, 2.0).w >= ten.w * 2 - 1);
    }

    #[test]
    fn the_icon_under_the_pointer_is_magnified_and_the_far_ones_are_not() {
        let layout = Layout::new(10, 1.0);
        let under = layout.rest_centres[4];
        let m = layout.magnification(Some(under));
        assert!((m[4] - MAGNIFY).abs() < 0.001);
        // the neighbours grow less, falling off with distance, symmetrically
        assert!(m[3] > 1.0 && m[3] < m[4]);
        assert!(m[2] < m[3]);
        assert!((m[3] - m[5]).abs() < 0.001);
        // beyond the reach nothing grows
        assert_eq!(m[9], 1.0);
        assert_eq!(m[0], 1.0);
        // no pointer: everything at rest
        assert!(layout.magnification(None).iter().all(|&s| s == 1.0));
    }

    #[test]
    fn the_capacity_is_what_a_layout_of_that_many_icons_would_fit() {
        for (fixed, divider_after) in [(2, Some(0)), (4, Some(1)), (3, None)] {
            for scale in [0.0, 1.0, 1.5, 2.0] {
                for avail in [100, 400, 900, 1700, 3000] {
                    let by_layout = (1..=512)
                        .take_while(|&n| {
                            Layout::with_divider(fixed + n, scale, divider_after).w <= avail
                        })
                        .last()
                        .unwrap_or(1);
                    assert_eq!(
                        Layout::capacity(fixed, scale, avail, divider_after),
                        by_layout,
                        "{fixed} fixed, {divider_after:?}, scale {scale}, {avail} px"
                    );
                }
            }
        }
    }

    #[test]
    fn an_icon_without_its_pixels_is_not_drawn_and_does_not_stop_the_program() {
        let mut img = Bgra::new(32, 32).unwrap();
        let before = img.clone();
        for icon in [
            Pixels {
                w: 0,
                h: 0,
                rgba: vec![],
            },
            Pixels {
                w: 4,
                h: 4,
                rgba: vec![255; 10],
            },
            Pixels {
                w: 0,
                h: 4,
                rgba: vec![255; 64],
            },
        ] {
            draw_icon(&mut img, &icon, 2.0, 2.0, 16.0);
        }
        assert_eq!(img, before);
    }

    #[test]
    fn the_plate_has_the_same_margin_on_both_sides_of_the_icons() {
        for divider_after in [None, Some(0), Some(2)] {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                let layout = Layout::with_divider(6, scale, divider_after);
                for magnified in [1.0, 1.8] {
                    let mut scales = vec![1.0; 6];
                    scales[3] = magnified;
                    let frame = layout.frame(&scales);
                    let (plate_x, _, plate_w, _) = frame.plate;
                    let first = frame.icons.first().unwrap();
                    let last = frame.icons.last().unwrap();
                    let left = first.x - plate_x;
                    let right = plate_x + plate_w - (last.x + last.size);
                    assert!(
                        (left - right).abs() < 0.01,
                        "divider {divider_after:?}, scale {scale}, magnified {magnified}: {left} left, {right} right"
                    );
                }
            }
        }
    }

    #[test]
    fn a_running_app_gets_a_dot_under_its_icon_and_the_others_do_not() {
        for flip in [false, true] {
            let mut layout = Layout::new(3, 1.0);
            layout.flip = flip;
            let frame = layout.frame(&[]);
            let mut img = Bgra::new(layout.w as u32, layout.h as u32).unwrap();
            draw_running(&mut img, &layout, &frame, &[false, true, false], &[], &[]);
            let lit = |i: usize| {
                let spot = frame.icons[i];
                let y = if flip {
                    spot.foot + spot.size + 4.5
                } else {
                    spot.foot + 4.5
                };
                img.data.as_chunks::<4>().0
                    [(y as usize) * img.w as usize + (spot.x + spot.size / 2.0) as usize][3]
            };
            assert!(lit(1) > 0, "flip {flip}: the running app is marked");
            assert_eq!(lit(0), 0, "flip {flip}");
            assert_eq!(lit(2), 0, "flip {flip}");
        }
    }

    #[test]
    fn the_plate_widens_around_magnified_icons_and_stays_centred_and_inside_the_window() {
        let layout = Layout::new(10, 1.0);
        let rest = layout.frame(&[]);
        for pointer in [
            layout.rest_centres[0],
            layout.rest_centres[4],
            layout.rest_centres[9],
        ] {
            let frame = layout.frame(&layout.magnification(Some(pointer)));
            assert!(frame.plate.2 > rest.plate.2, "the plate grows");
            assert!(
                (frame.plate.0 * 2.0 + frame.plate.2 - layout.w as f32).abs() < 0.01,
                "centred"
            );
            assert!(
                frame.plate.0 >= 0.0 && frame.plate.0 + frame.plate.2 <= layout.w as f32,
                "inside"
            );
            // the plate is as tall as ever, and the icons keep their feet on it
            assert_eq!(frame.plate.3, rest.plate.3);
            assert!(frame.icons.iter().all(|i| i.foot == rest.icons[0].foot));
        }
    }

    #[test]
    fn a_magnified_icon_still_fits_in_the_window_headroom() {
        let layout = Layout::new(10, 1.0);
        let m = layout.magnification(Some(layout.rest_centres[4]));
        let frame = layout.frame(&m);
        let top = frame.icons[4].foot - frame.icons[4].size - LIFT;
        assert!(top >= 0.0, "icon top at {top}");
    }

    #[test]
    fn the_pointer_finds_the_icon_under_it_even_above_the_plate() {
        let layout = Layout::new(3, 1.0);
        let frame = layout.frame(&[]);
        let mid_y = layout.plate_y + layout.plate_h / 2.0;
        let centre = |i: usize| layout.rest_centres[i];
        assert_eq!(frame.icon_at(&layout, (centre(0), mid_y)), Some(0));
        assert_eq!(frame.icon_at(&layout, (centre(2), mid_y)), Some(2));
        // just above the icons' tops, where a magnified one would reach (6 px of slack, as in MacDock)
        let top = frame.icons[1].foot - layout.icon;
        assert_eq!(frame.icon_at(&layout, (centre(1), top - 5.0)), Some(1));
        assert_eq!(frame.icon_at(&layout, (centre(1), top - 8.0)), None);
        // outside the plate across, or far above it
        assert_eq!(frame.icon_at(&layout, (frame.plate.0 - 5.0, mid_y)), None);
        assert_eq!(frame.icon_at(&layout, (centre(1), 0.0)), None);
    }

    #[test]
    fn the_plate_is_glass_the_corners_are_clear_and_the_icon_is_drawn() {
        let layout = Layout::new(3, 1.0);
        let wall = wallpaper(layout.w as u32, layout.h as u32);
        let img = render(&layout, Some(&wall), &[Some(&red_icon()), None, None]).unwrap();
        let frame = layout.frame(&[]);
        let px = |x: i32, y: i32| {
            let o = ((y * img.w as i32 + x) * 4) as usize;
            [
                img.data[o],
                img.data[o + 1],
                img.data[o + 2],
                img.data[o + 3],
            ]
        };
        assert_eq!(px(0, 0)[3], 0, "outside the plate is transparent");
        // between two icons the plate shows the wallpaper through (BGRA 60,120,180: reddish, opaque)
        let gap_x = (frame.icons[0].x + layout.icon + 2.0) as i32;
        let mid_y = (layout.plate_y + layout.plate_h / 2.0) as i32;
        let g = px(gap_x, mid_y);
        assert_eq!(g[3], 255);
        assert!(
            g[2] > g[0],
            "the wallpaper's red should beat its blue: {g:?}"
        );
        // the red icon's centre is red, in BGRA
        let c = px(
            (frame.icons[0].x + layout.icon / 2.0) as i32,
            (frame.icons[0].foot - layout.icon / 2.0) as i32,
        );
        assert_eq!(c, [0, 0, 255, 255]);
    }

    #[test]
    fn without_a_wallpaper_the_plate_is_still_drawn() {
        let layout = Layout::new(2, 1.0);
        let img = render(&layout, None, &[None, None]).unwrap();
        let frame = layout.frame(&[]);
        let o = (((layout.plate_y + layout.plate_h / 2.0) as i32 * img.w as i32
            + (frame.plate.0 + 2.0) as i32)
            * 4) as usize;
        assert!(img.data[o + 3] > 100);
    }

    #[test]
    fn a_magnified_icon_covers_more_and_a_glowing_one_rises() {
        let layout = Layout::new(3, 1.0);
        let wall = wallpaper(layout.w as u32, layout.h as u32);
        let icon = red_icon();
        let icons = [Some(&icon), Some(&icon), Some(&icon)];
        let red = |img: &Bgra| {
            img.data
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[2] > 200 && p[0] < 60)
                .count()
        };
        let rest_frame = layout.frame(&[]);
        let rest_plate = render_plate(&layout, &rest_frame, Some(&wall)).unwrap();
        let rest = compose(&layout, &rest_frame, &rest_plate, &icons, &[]);

        let big_frame = layout.frame(&layout.magnification(Some(layout.rest_centres[1])));
        let big_plate = render_plate(&layout, &big_frame, Some(&wall)).unwrap();
        let big = compose(&layout, &big_frame, &big_plate, &icons, &[0.0, 1.0, 0.0]);
        assert!(
            red(&big) > red(&rest) + 1000,
            "{} vs {}",
            red(&big),
            red(&rest)
        );
    }

    #[test]
    fn the_launcher_is_followed_by_a_divider_between_it_and_the_first_app() {
        let layout = Layout::new(4, 1.0);
        assert!(layout.divider > 0.0);
        let frame = layout.frame(&[]);
        let x = frame.divider_x.expect("a divider");
        assert!(x > frame.icons[0].x + layout.icon && x < frame.icons[1].x);
        // the apps after it are one icon and a gap apart, as before
        assert_eq!(
            layout.rest_centres[2] - layout.rest_centres[1],
            layout.icon + layout.gap
        );
        // alone, the launcher needs no divider
        let alone = Layout::new(1, 1.0);
        assert_eq!(alone.divider, 0.0);
        assert_eq!(alone.frame(&[]).divider_x, None);
    }

    #[test]
    fn the_launcher_picture_is_a_rounded_tile_with_white_dots() {
        let icon = launcher_icon();
        assert_eq!((icon.w, icon.h), (128, 128));
        let px = |x: u32, y: u32| {
            let o = ((y * 128 + x) * 4) as usize;
            [
                icon.rgba[o],
                icon.rgba[o + 1],
                icon.rgba[o + 2],
                icon.rgba[o + 3],
            ]
        };
        assert_eq!(px(0, 0)[3], 0, "the corner is clear");
        assert_eq!(px(64, 64)[0], 255, "the middle dot is white");
        let between = px(64 - 13, 64 - 13);
        assert!(
            between[0] < 200 && between[3] == 255,
            "the tile shows between the dots: {between:?}"
        );
    }

    #[test]
    fn the_capacity_is_the_most_icons_whose_window_fits() {
        let avail = 1200;
        let n = Layout::capacity(2, 1.0, avail, Some(0));
        assert!(Layout::with_divider(2 + n, 1.0, Some(0)).w <= avail);
        assert!(Layout::with_divider(2 + n + 1, 1.0, Some(0)).w > avail);
        // arrows at the ends take room from the apps
        assert!(Layout::capacity(4, 1.0, avail, Some(1)) < n);
        // a bigger scale fits fewer
        assert!(Layout::capacity(2, 2.0, avail, Some(0)) < n);
    }

    #[test]
    fn the_divider_can_follow_any_item() {
        let layout = Layout::with_divider(5, 1.0, Some(1));
        let frame = layout.frame(&[]);
        let x = frame.divider_x.expect("a divider");
        assert!(x > frame.icons[1].x + frame.icons[1].size);
        assert!(x < frame.icons[2].x);
        assert!(Layout::with_divider(5, 1.0, None)
            .frame(&[])
            .divider_x
            .is_none());
        assert!(
            Layout::with_divider(2, 1.0, Some(1))
                .frame(&[])
                .divider_x
                .is_none(),
            "none after the last"
        );
    }

    #[test]
    fn the_two_arrows_point_opposite_ways() {
        assert_ne!(arrow_icon(true), arrow_icon(false));
    }

    #[test]
    fn a_dock_at_the_top_hangs_from_the_top_of_its_window() {
        let up = Layout::new(4, 1.0);
        let down = Layout::new(4, 1.0).flipped(true);
        assert_eq!((up.w, up.h), (down.w, down.h), "the same window");
        assert!(down.plate_y < up.plate_y, "the plate is at the top");
        let frame = down.frame(&[]);
        // icons hang from the plate's top padding, and at rest sit inside the plate
        let spot = frame.icons[0];
        assert!(spot.foot >= down.plate_y && spot.foot + spot.size <= down.plate_y + down.plate_h);
        // a magnified icon reaches further down, not up
        let big = down.frame(&[1.75, 1.0, 1.0, 1.0]);
        assert!(big.icons[0].foot + big.icons[0].size > spot.foot + spot.size);
        assert_eq!(big.icons[0].foot, spot.foot);
        // the pointer is on the dock from the top of the window down to just under the icons, not at its foot
        let x = spot.x + spot.size / 2.0;
        assert_eq!(frame.icon_at(&down, (x, 1.0)), Some(0));
        assert_eq!(frame.icon_at(&down, (x, down.h as f32 - 1.0)), None);
        assert!(down.in_zone(1.0) && !down.in_zone(down.h as f32 - 1.0));
        assert!(up.in_zone(up.h as f32 - 1.0) && !up.in_zone(1.0));
    }

    #[test]
    fn the_page_name_is_drawn_in_the_strip_under_the_icons_and_gives_way_to_a_raised_icon() {
        let name = crate::text::render("Work", crate::text::Font::ui(10), (255, 255, 255)).unwrap();
        for flip in [false, true] {
            let layout = Layout::new(4, 1.0).flipped(flip);
            let frame = layout.frame(&[]);
            let wall = wallpaper(layout.w as u32, layout.h as u32);
            let plate = render_plate(&layout, &frame, Some(&wall)).unwrap();
            let icons = [None, None, None, None];
            let bare = compose(&layout, &frame, &plate, &icons, &[0.0; 4]);
            let mut named = bare.clone();
            draw_caption(&mut named, &layout, &frame, &name, 1.0);
            // what changed is under the icons (above them, for a dock at the top, is the plate's edge) and inside the plate
            let (px, py, pw, ph) = frame.plate;
            let icon_bottom = frame.icons[0].foot + if flip { frame.icons[0].size } else { 0.0 };
            let mut changed = 0;
            for y in 0..bare.h {
                for x in 0..bare.w {
                    let o = ((y * bare.w + x) * 4) as usize;
                    if bare.data[o..o + 4] != named.data[o..o + 4] {
                        changed += 1;
                        let (fx, fy) = (x as f32, y as f32);
                        assert!(fx >= px && fx <= px + pw && fy >= icon_bottom && fy <= py + ph);
                    }
                }
            }
            assert!(changed > 20, "the name is drawn ({changed} px)");
            // an icon raised towards it hides it
            let mut hidden = bare.clone();
            draw_caption(&mut hidden, &layout, &frame, &name, 0.0);
            assert_eq!(hidden, bare);
        }
    }

    #[test]
    fn a_hidden_dock_shows_only_its_handle_at_the_edge() {
        let layout = Layout::new(4, 1.0);
        let wall = wallpaper(layout.w as u32, layout.h as u32);
        let shown = render(&layout, Some(&wall), &[None, None, None, None]).unwrap();
        let hidden = hiding(&shown, &layout, 0.0);
        let at = |img: &Bgra, x: i32, y: i32| img.data[((y * img.w as i32 + x) * 4 + 3) as usize];
        let (hx, hy, hw, hh) = handle_rect(&layout);
        // the plate is gone, the handle is there
        let (px, py) = (layout.w / 2, (layout.plate_y + layout.plate_h / 2.0) as i32);
        assert!(at(&shown, px, py) > 0);
        assert_eq!(at(&hidden, px, py), 0);
        assert!(at(&hidden, (hx + hw / 2.0) as i32, (hy + hh / 2.0) as i32) > 0x40);
        // fully shown is the picture itself
        assert_eq!(hiding(&shown, &layout, 1.0), shown);
        // halfway is in between: some of the plate moved, the handle partly there
        let half = hiding(&shown, &layout, 0.5);
        assert_ne!(half, shown);
        assert_ne!(half, hidden);
        // at the top of the screen it all goes the other way
        let top = Layout::new(4, 1.0).flipped(true);
        let (_, ty, _, th) = handle_rect(&top);
        assert!(
            ty < top.h as f32 / 2.0 && th > 0.0,
            "the handle is at the top"
        );
    }
}
