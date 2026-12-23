//! Tells the user something went wrong that they would otherwise never know.

use windows::core::{w, HSTRING};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
};

/// Show `text` in a message box and return at once. The box lives on a thread of its own, so the dock keeps
/// drawing and answering while it is up, and it can be shown from any thread.
pub fn show(text: impl Into<String>) {
    // A test run must not put a box on the screen.
    if cfg!(test) {
        return;
    }
    let text = HSTRING::from(text.into());
    let _ = std::thread::Builder::new()
        .name("rostod-notice".into())
        .spawn(move || message_box(&text));
}

/// Show `text` in a message box and return when it is closed. For a program that would end before a box shown on
/// another thread was seen, such as the update's helper.
pub fn show_and_wait(text: impl Into<String>) {
    if cfg!(test) {
        return;
    }
    message_box(&HSTRING::from(text.into()));
}

fn message_box(text: &HSTRING) {
    // SAFETY: `text` and the caption are NUL-terminated and outlive the call, and there is no owner window.
    unsafe {
        MessageBoxW(
            None,
            text,
            w!("Rostod"),
            MB_OK | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND,
        );
    }
}
