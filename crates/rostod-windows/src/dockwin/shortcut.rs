//! The summon shortcut: registering it, and what happens when it is pressed.

use super::*;

/// Make the summon shortcut `text` (empty for none), if it is not already.
pub(super) fn sync_hotkey(state: &mut State, text: &str) {
    if state.hotkey_text.as_deref() == Some(text) {
        return;
    }
    state.hotkey_text = Some(text.to_string());
    if let (Some(manager), Some(old)) = (state.hotkeys.as_ref(), state.hotkey_reg.take()) {
        if let Err(why) = manager.unregister(old) {
            log::note("releasing the old summon shortcut", &why);
        }
    }
    if text.is_empty() {
        return;
    }
    if state.hotkeys.is_none() {
        state.hotkeys = match GlobalHotKeyManager::new() {
            Ok(manager) => Some(manager),
            Err(why) => {
                log::note("starting the summon shortcut's manager", &why);
                None
            }
        };
    }
    let (Some(manager), Some(key)) = (
        state.hotkeys.as_ref(),
        crate::hotkey::hotkey_from_text(text),
    ) else {
        return;
    };
    if manager.register(key).is_ok() {
        state.hotkey_reg = Some(key);
    }
}

/// Whether the summon shortcut in the preferences is the one the system is holding for us (true too when there is
/// none, which is not a failure).
pub fn hotkey_ok() -> bool {
    STATE.with(|s| {
        s.borrow().as_ref().is_none_or(|state| {
            state.hotkey_text.as_deref() == Some("") || state.hotkey_reg.is_some()
        })
    })
}

/// The shortcut was pressed: bring the dock out if it is hidden, and open its page menu.
pub(super) fn summon(hwnd: HWND) {
    let wake = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let state = s.as_mut()?;
        state.summon_until = Some(Instant::now() + std::time::Duration::from_millis(SUMMON_MS));
        state.away_since = None;
        let before = state.reveal_goal;
        state.reveal_goal = 1.0;
        (before != 1.0 && !state.animating).then(|| {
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
    page_menu();
}
