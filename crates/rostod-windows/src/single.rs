//! Single-instance guard.
//!
//! A session-local named mutex decides who is the primary instance. A second
//! launch signals the primary through a named event and exits, so the running
//! dock comes forward instead of a duplicate process appearing.

use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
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
    // SAFETY: `MUTEX_NAME` is static and NUL-terminated. `GetLastError` is read straight after `CreateMutexW`, before anything
    // can change it, and `mutex` is a handle this function owns.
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
    // SAFETY: the event name is static and NUL-terminated, and the handle is closed once, after its only use.
    unsafe {
        if let Ok(event) = CreateEventW(None, false, false, SHOW_EVENT_NAME) {
            let _ = SetEvent(event);
            let _ = CloseHandle(event);
        }
    }
}

/// Watch for second launches, and call `on_request` for each: the running copy comes forward instead.
pub fn watch_activation_requests(on_request: impl Fn() + Send + 'static) {
    // SAFETY: the event name is static and NUL-terminated. The handle is kept for the life of this thread, which only waits on it.
    std::thread::spawn(move || unsafe {
        let Ok(event) = CreateEventW(None, false, false, SHOW_EVENT_NAME) else {
            return;
        };
        loop {
            if WaitForSingleObject(event, INFINITE) == WAIT_OBJECT_0 {
                on_request();
            }
        }
    });
}
