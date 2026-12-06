//! Single-instance guard.
//!
//! A session-local named mutex decides who is the primary instance. A second
//! launch signals the primary through a named event and exits, so the running
//! menu toggles itself instead of a duplicate process appearing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject, INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_SHOWNORMAL,
};

const MUTEX_NAME: windows::core::PCWSTR = w!("Local\\Rostod.Primary");
const SHOW_EVENT_NAME: windows::core::PCWSTR = w!("Local\\Rostod.Show");

pub enum Acquired {
    /// This process owns the mutex for as long as the guard lives.
    Primary(Guard),
    /// Another instance is already running.
    Secondary,
}

pub struct Guard {
    _mutex: HANDLE,
}

pub fn acquire() -> Acquired {
    unsafe {
        match CreateMutexW(None, false, MUTEX_NAME) {
            Ok(mutex) => {
                // CreateMutexW succeeded in both cases; the error tells us which.
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(mutex);
                    Acquired::Secondary
                } else {
                    Acquired::Primary(Guard { _mutex: mutex })
                }
            }
            // If the call itself fails, don't refuse to start.
            Err(_) => Acquired::Primary(Guard {
                _mutex: HANDLE::default(),
            }),
        }
    }
}

/// Ask the primary instance to toggle itself, like the Windows Start button.
pub fn ask_existing_to_toggle() {
    unsafe {
        if let Ok(event) = CreateEventW(None, false, false, SHOW_EVENT_NAME) {
            let _ = SetEvent(event);
            let _ = CloseHandle(event);
        }
    }
}

/// Un-hide the menu window directly.
///
/// A hidden window does not get repainted, so the flag-and-repaint route cannot
/// bring it back on its own; showing the HWND also restarts the frame loop.
/// Returns false when the window does not exist yet.
pub fn raise_primary_window() -> bool {
    unsafe {
        let Ok(window) = FindWindowW(None, w!("Rostod")) else {
            return false;
        };
        if window.is_invalid() {
            return false;
        }
        let _ = ShowWindow(window, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(window);
        true
    }
}

/// Watch for second launches: hide a visible panel, show a hidden one.
pub fn watch_activation_requests(
    show_requested: Arc<AtomicBool>,
    hide_requested: Arc<AtomicBool>,
    ctx: eframe::egui::Context,
) {
    std::thread::spawn(move || unsafe {
        let Ok(event) = CreateEventW(None, false, false, SHOW_EVENT_NAME) else {
            return;
        };
        loop {
            if WaitForSingleObject(event, INFINITE) == WAIT_OBJECT_0 {
                if primary_visible() {
                    hide_requested.store(true, Ordering::Relaxed);
                } else {
                    show_requested.store(true, Ordering::Relaxed);
                    raise_primary_window();
                }
                ctx.request_repaint();
            }
        }
    });
}

/// Whether the running panel's window is currently on screen.
fn primary_visible() -> bool {
    unsafe {
        match FindWindowW(None, w!("Rostod")) {
            Ok(window) if !window.is_invalid() => IsWindowVisible(window).as_bool(),
            _ => false,
        }
    }
}
