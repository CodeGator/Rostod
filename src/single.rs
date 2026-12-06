//! Single-instance guard.
//!
//! A session-local named mutex decides who is the primary instance. A second
//! launch signals the primary through a named event and exits, so the running
//! menu raises itself instead of a duplicate process appearing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SetForegroundWindow, ShowWindow, SW_SHOWNORMAL,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject, INFINITE,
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

/// Ask the primary instance to reveal itself.
pub fn ask_existing_to_show() {
    unsafe {
        if let Ok(event) = CreateEventW(None, false, false, SHOW_EVENT_NAME) {
            let _ = SetEvent(event);
            let _ = CloseHandle(event);
        }
    }
    raise_primary_window();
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

/// Watch for second launches and trip the same flag the hotkey uses.
pub fn watch_show_requests(show_requested: Arc<AtomicBool>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || unsafe {
        let Ok(event) = CreateEventW(None, false, false, SHOW_EVENT_NAME) else {
            return;
        };
        loop {
            if WaitForSingleObject(event, INFINITE) == WAIT_OBJECT_0 {
                show_requested.store(true, Ordering::Relaxed);
                raise_primary_window();
                ctx.request_repaint();
            }
        }
    });
}
