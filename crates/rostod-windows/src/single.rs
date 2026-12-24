//! Single-instance guard.
//!
//! A session-local named mutex decides who is the primary instance. A second launch signals the primary through a
//! named event and exits, so the running dock comes forward instead of a duplicate process appearing.
//!
//! The event is created *before* the mutex, and the primary keeps its handle for as long as it runs. Whoever finds
//! the mutex taken can therefore rely on the event existing and staying alive: a signal sent at any moment, even
//! before the primary has started listening, waits there until it is heard, and is never lost with a handle that
//! was closed too soon.

use windows::core::HSTRING;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject, INFINITE,
};

const MUTEX_NAME: &str = r"Local\Rostod.Primary";
const SHOW_EVENT_NAME: &str = r"Local\Rostod.Show";

pub enum Acquired {
    /// This process owns the mutex for as long as the guard lives.
    Primary(Guard),
    /// Another instance is already running; [`Signal::raise`] asks it to come forward.
    Secondary(Signal),
}

/// Keeps this process the primary instance, and keeps the event a second launch signals alive.
pub struct Guard {
    mutex: HANDLE,
    event: HANDLE,
    event_name: HSTRING,
}

/// The way a second launch reaches the primary.
pub struct Signal {
    event: HANDLE,
}

/// Become the primary instance, or find out that there already is one.
pub fn acquire() -> Acquired {
    acquire_as(MUTEX_NAME, SHOW_EVENT_NAME)
}

fn acquire_as(mutex_name: &str, event_name: &str) -> Acquired {
    let (mutex_name, event_name) = (HSTRING::from(mutex_name), HSTRING::from(event_name));
    // SAFETY: the name is a NUL-terminated `HSTRING` that outlives the call. This opens the event if another
    // process made it first, so both sides end up holding the same one.
    let event = unsafe { CreateEventW(None, false, false, &event_name) }.unwrap_or_default();
    // SAFETY: as above. `GetLastError` is read straight after `CreateMutexW`, before anything can change it.
    let (mutex, existed) = unsafe {
        match CreateMutexW(None, false, &mutex_name) {
            Ok(mutex) => (mutex, GetLastError() == ERROR_ALREADY_EXISTS),
            // If the call itself fails, don't refuse to start.
            Err(_) => (HANDLE::default(), false),
        }
    };
    if existed {
        close(mutex);
        return Acquired::Secondary(Signal { event });
    }
    Acquired::Primary(Guard {
        mutex,
        event,
        event_name,
    })
}

impl Signal {
    /// Ask the primary instance to come forward, like the Windows Start button, and let go of the event.
    pub fn raise(self) {
        if !self.event.is_invalid() {
            // SAFETY: `event` is an open event handle that this value owns.
            let _ = unsafe { SetEvent(self.event) };
        }
        // `Drop` closes the handle.
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        close(self.event);
    }
}

impl Guard {
    /// Watch for second launches, and call `on_request` for each: the running copy comes forward instead.
    ///
    /// A launch that signalled before this was called is heard too: the event stays set until someone waits for it.
    pub fn watch_activation_requests(&self, on_request: impl Fn() + Send + 'static) {
        let name = self.event_name.clone();
        std::thread::spawn(move || {
            // SAFETY: the name is a NUL-terminated `HSTRING`. The guard holds the event open, so this opens the one
            // second launches signal rather than making a new one.
            let Ok(event) = (unsafe { CreateEventW(None, false, false, &name) }) else {
                return;
            };
            loop {
                // SAFETY: `event` stays open for the life of this thread, which only waits on it.
                if unsafe { WaitForSingleObject(event, INFINITE) } != WAIT_OBJECT_0 {
                    // A failed wait fails again at once; looping on it would spin a core for the rest of the session.
                    crate::log::note("watching for a second launch", &"the wait failed");
                    break;
                }
                on_request();
            }
        });
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        close(self.mutex);
        close(self.event);
    }
}

fn close(handle: HANDLE) {
    if !handle.is_invalid() {
        // SAFETY: `handle` is one this module opened and closes once, from the `Drop` of the value that owns it.
        let _ = unsafe { CloseHandle(handle) };
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    /// Names no real Rostod, and no other test, uses.
    fn names(test: &str) -> (String, String) {
        let id = std::process::id();
        (
            format!(r"Local\Rostod.Test.{test}.{id}.Primary"),
            format!(r"Local\Rostod.Test.{test}.{id}.Show"),
        )
    }

    #[test]
    fn the_first_launch_is_primary_and_the_next_is_not() {
        let (m, e) = names("first");
        let Acquired::Primary(_guard) = acquire_as(&m, &e) else {
            panic!("the first launch should be primary");
        };
        assert!(matches!(acquire_as(&m, &e), Acquired::Secondary(_)));
    }

    #[test]
    fn a_signal_sent_before_anyone_listens_is_still_heard() {
        let (m, e) = names("early");
        let Acquired::Primary(guard) = acquire_as(&m, &e) else {
            panic!("the first launch should be primary");
        };
        let Acquired::Secondary(signal) = acquire_as(&m, &e) else {
            panic!("the second launch should not be primary");
        };
        // The second launch signals and exits before the primary has started to listen.
        signal.raise();

        let (tx, rx) = mpsc::channel();
        guard.watch_activation_requests(move || {
            let _ = tx.send(());
        });
        assert!(
            rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "the early signal was lost"
        );
    }

    #[test]
    fn every_later_launch_is_heard_too() {
        let (m, e) = names("later");
        let Acquired::Primary(guard) = acquire_as(&m, &e) else {
            panic!("the first launch should be primary");
        };
        let (tx, rx) = mpsc::channel();
        guard.watch_activation_requests(move || {
            let _ = tx.send(());
        });
        for _ in 0..3 {
            let Acquired::Secondary(signal) = acquire_as(&m, &e) else {
                panic!("a later launch should not be primary");
            };
            signal.raise();
            assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        }
    }
}
