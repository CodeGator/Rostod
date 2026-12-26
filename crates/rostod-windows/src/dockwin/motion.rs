//! Everything that moves: scrolling, the magnifying animation, hover, and auto-hide.

use super::*;

/// How many icons a notch of the mouse wheel scrolls.
pub(super) const SCROLL_WHEEL: isize = 3;

/// How far an arrow click scrolls: all but one of the icons in view, so the one at the edge you scrolled from
/// ends up at the opposite edge. That icon is the landmark that shows how far you went.
pub(super) fn page_of_icons() -> isize {
    let in_view = STATE.with(|s| s.borrow().as_ref().map_or(0, |st| st.entries.len()));
    in_view.saturating_sub(1).max(1) as isize
}

/// Scroll the apps by `delta` icons (positive: left, so later ones come into view). The row wraps round, so
/// there is no end to stop at; `redraw` takes the remainder.
pub(super) fn scroll_by(hwnd: HWND, delta: isize, animate: bool) {
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            state.scroll += delta;
            state.keep_wall = true;
            if animate {
                state.scroll_anim = 1.0;
                state.scroll_dir = if delta > 0 { 1.0 } else { -1.0 };
            }
        }
    });
    redraw(hwnd);
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        (!state.animating).then(|| {
            state.animating = true;
            state.last_tick = Instant::now();
        })
    });
    if start.is_some() {
        // SAFETY: `hwnd` is the dock's window and this runs on its thread; with no callback the timer posts `WM_TIMER` to it.
        unsafe {
            SetTimer(Some(hwnd), ANIM_TIMER, ANIM_MS, None);
        }
    }
}

/// The button let go: stop scrolling.
pub(super) fn stop_repeat(hwnd: HWND) {
    let had = STATE.with(|s| {
        s.borrow_mut()
            .as_mut()
            .is_some_and(|st| st.repeat.take().is_some())
    });
    if had {
        // SAFETY: `hwnd` is the dock's window; killing a timer that is not set is harmless.
        unsafe {
            let _ = KillTimer(Some(hwnd), REPEAT_TIMER);
        }
    }
}

/// While a scroll arrow is held: after a moment, an icon at a time until the button comes up (which may be
/// somewhere else than over the dock, so the button itself is asked).
pub(super) fn repeat_tick(hwnd: HWND) {
    // SAFETY: `GetAsyncKeyState` takes a virtual-key code and no pointers.
    let held = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
    let step = STATE.with(|s| {
        let s = s.borrow();
        s.as_ref()
            .and_then(|st| st.repeat)
            .filter(|(_, since)| since.elapsed().as_millis() >= HOLD_DELAY_MS)
            .map(|(dir, _)| dir)
    });
    if !held {
        stop_repeat(hwnd);
    } else if let Some(dir) = step {
        scroll_by(hwnd, dir, false);
    }
}

/// The pointer moved over the window, or left it (`None`): remember where, and wake the animation.
pub(super) fn hover(hwnd: HWND, at: Option<(i32, i32)>) {
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        if at.is_some() && !state.tracking {
            state.tracking = true;
            // SAFETY: the `TRACKMOUSEEVENT` is fully set (size, flags, window) and lives through the call.
            unsafe {
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
            }
        }
        state.pointer = at.map(|(x, y)| (x as f32, y as f32));
        (!state.animating).then(|| {
            state.animating = true;
            state.last_tick = Instant::now();
        })
    });
    if start.is_some() {
        // SAFETY: `hwnd` is the dock's window and this runs on its thread; with no callback the timer posts `WM_TIMER` to it.
        unsafe {
            SetTimer(Some(hwnd), ANIM_TIMER, ANIM_MS, None);
        }
    }
}

/// `v` moved toward `goal` by the share `k` of the way, snapping once it is close.
pub(super) fn approach(v: f32, goal: f32, k: f32) -> f32 {
    let next = v + (goal - v) * k;
    if (goal - next).abs() < 0.002 {
        goal
    } else {
        next
    }
}

/// While auto-hide is on: look at where the pointer is. It brings the dock out when it reaches the handle at the
/// screen's edge, and sends it away once it has been away from the dock a moment, with nothing open from it and
/// no button held. (The pointer is read directly: a hidden dock has nothing under it to send mouse messages.)
pub(super) fn auto_poll(hwnd: HWND) {
    let wake = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        if !state.auto_hide {
            return None;
        }
        let layout = state.layout.as_ref()?;
        let mut at = POINT::default();
        // SAFETY: `at` is a valid `POINT` for `GetCursorPos` to write into.
        unsafe { GetCursorPos(&mut at).ok()? };
        let (x, y) = (
            (at.x - state.origin.0) as f32,
            (at.y - state.origin.1) as f32,
        );
        let sc = layout.scale;
        let h = layout.h as f32;
        let (hx, _, hw, _) = dockpaint::handle_rect(layout);
        // the handle's zone: a strip along the screen's edge, a little wider than the handle itself
        let near_edge = if layout.flip {
            y <= 26.0 * sc && y >= -60.0 * sc
        } else {
            y >= h - 26.0 * sc && y <= h + 60.0 * sc
        };
        let in_handle = near_edge && x >= hx - 80.0 * sc && x <= hx + hw + 80.0 * sc;
        // the dock's own zone: the plate with room round it
        let frame = layout.frame(&state.scales);
        let (px, _, pw, _) = frame.plate;
        let in_dock = x >= px - 24.0 * sc
            && x <= px + pw + 24.0 * sc
            && if layout.flip {
                y <= layout.plate_y + layout.plate_h + 40.0 * sc && y >= -60.0 * sc
            } else {
                y >= layout.plate_y - 40.0 * sc && y <= h + 60.0 * sc
            };
        let busy = dockmenu::is_open()
            || dockinput::is_open()
            || dockprefs::is_open()
            || dockabout::is_open()
            || dockguide::is_open()
            || dockupdate::is_open()
            || state.summon_until.is_some_and(|t| Instant::now() < t)
            // SAFETY: `GetAsyncKeyState` takes a virtual-key code and no pointers.
            || unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
        let before = state.reveal_goal;
        if state.reveal_goal >= 1.0 {
            if in_dock || busy {
                state.away_since = None;
            } else {
                let since = *state.away_since.get_or_insert_with(Instant::now);
                if since.elapsed().as_millis() >= HIDE_DELAY_MS {
                    state.reveal_goal = 0.0;
                    state.away_since = None;
                }
            }
        } else if in_handle || (in_dock && state.reveal > 0.3) {
            state.reveal_goal = 1.0;
            state.away_since = None;
        }
        (state.reveal_goal != before && !state.animating).then(|| {
            state.animating = true;
            state.last_tick = Instant::now();
        })
    });
    if wake.is_some() {
        // SAFETY: `hwnd` is the dock's window and this runs on its thread; with no callback the timer posts `WM_TIMER` to it.
        unsafe {
            SetTimer(Some(hwnd), ANIM_TIMER, ANIM_MS, None);
        }
    }
}

/// One animation step: sizes follow the pointer's magnification, and the icon under it glows and rises. The timer
/// stops once everything has settled.
/// How long an app that shows no window is left hopping before the dock gives up on it.
const LAUNCH_HOP_SECS: u64 = 12;
/// How long one hop and the rest after it last, and how much of that is the hop.
const HOP_PERIOD: f32 = 0.75;
const HOP_SHARE: f32 = 0.75;

/// How high an icon is in its hop `seconds` after the app was started: 0 (on the dock) to 1 (the top).
pub(super) fn hop(seconds: f32) -> f32 {
    let at = seconds.rem_euclid(HOP_PERIOD) / HOP_PERIOD;
    if at >= HOP_SHARE {
        return 0.0;
    }
    (std::f32::consts::PI * at / HOP_SHARE).sin()
}

/// `key`'s app was just started: its icon hops until it has a window.
pub(super) fn begin_hop(hwnd: HWND, key: &str) {
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        state.launching.insert(key.to_string(), Instant::now());
        (!state.animating).then(|| {
            state.animating = true;
            state.last_tick = Instant::now();
        })
    });
    if start.is_some() {
        // SAFETY: `hwnd` is the dock's window and this runs on its thread; with no callback the timer posts `WM_TIMER` to it.
        unsafe {
            SetTimer(Some(hwnd), ANIM_TIMER, ANIM_MS, None);
        }
    }
}

pub(super) fn tick(hwnd: HWND) {
    let settled = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(state) = s.as_mut() else { return true };
        let Some(layout) = state.layout.as_ref() else {
            state.animating = false;
            return true;
        };
        let now = Instant::now();
        let dt = now.duration_since(state.last_tick).as_secs_f32().min(0.1);
        state.last_tick = now;
        let (k, kg) = (
            1.0 - (-FOLLOW_RATE * dt).exp(),
            1.0 - (-GLOW_RATE * dt).exp(),
        );

        // Is the pointer on the dock? Judged against the plate as it is now.
        let current = layout.frame(&state.scales);
        let hovered = state.pointer.and_then(|p| current.icon_at(layout, p));
        let on_dock = hovered.is_some()
            || state.pointer.is_some_and(|(x, y)| {
                x >= current.plate.0 && x <= current.plate.0 + current.plate.2 && layout.in_zone(y)
            });
        // Magnification targets come from the resting layout, so they do not feed back on themselves.
        let mut targets = layout.magnification(state.pointer.filter(|_| on_dock).map(|p| p.0));
        // The scroll arrows stay put: they do not grow, rise or glow under the pointer.
        let still = |i: usize| matches!(state.slots.get(i), Some(Slot::Prev | Slot::Next));
        for (i, target) in targets.iter_mut().enumerate() {
            if still(i) {
                *target = 1.0;
            }
        }

        let mut moving = false;
        if !state.launching.is_empty() {
            // an app that has opened a window has started; one that never does is given up on
            if now.duration_since(state.last_scan) >= std::time::Duration::from_millis(300) {
                state.last_scan = now;
                state.running = running::running_keys(&running::scan(), &state.entries);
            }
            let open = &state.running;
            state.launching.retain(|key, since| {
                !open.contains(key) && now.duration_since(*since).as_secs() < LAUNCH_HOP_SECS
            });
            moving |= !state.launching.is_empty();
        }
        if state.scroll_anim > 0.0 {
            state.scroll_anim = approach(state.scroll_anim, 0.0, 1.0 - (-SCROLL_RATE * dt).exp());
            moving = true;
        }
        let kr = 1.0 - (-REVEAL_RATE * dt).exp();
        state.reveal = approach(state.reveal, state.reveal_goal, kr);
        moving |= state.reveal != state.reveal_goal;
        for i in 0..state.scales.len() {
            state.scales[i] = approach(state.scales[i], targets[i], k);
            let goal = if hovered == Some(i) && !still(i) {
                1.0
            } else {
                0.0
            };
            state.glows[i] = approach(state.glows[i], goal, kg);
            moving |= state.scales[i] != targets[i] || state.glows[i] != goal;
        }
        if !moving {
            state.animating = false;
        }
        !moving
    });
    paint(hwnd);
    if settled {
        // SAFETY: `hwnd` is the dock's window; killing a timer that is not set is harmless.
        unsafe {
            let _ = KillTimer(Some(hwnd), ANIM_TIMER);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_starting_apps_icon_hops_up_and_rests_then_hops_again() {
        assert_eq!(hop(0.0), 0.0);
        let top = hop(HOP_PERIOD * HOP_SHARE / 2.0);
        assert!((top - 1.0).abs() < 0.001, "{top}");
        assert_eq!(hop(HOP_PERIOD * 0.8), 0.0, "at rest between hops");
        assert!((hop(HOP_PERIOD + HOP_PERIOD * HOP_SHARE / 2.0) - 1.0).abs() < 0.001);
        for n in 0..200 {
            let h = hop(n as f32 * 0.037);
            assert!((0.0..=1.0).contains(&h), "{h}");
        }
    }
}
