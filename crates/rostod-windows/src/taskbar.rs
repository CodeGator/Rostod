//! The identity Windows knows Rostod by.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::core::PCWSTR;
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

/// The identity shared by the running app and its Start entry, so Windows treats them as one thing.
pub const APP_ID: &str = "CodeGator.Rostod";

/// Give this process the same identity as the Start entry. Run it before any window is created.
pub fn set_process_app_id() {
    let app_id: Vec<u16> = OsStr::new(APP_ID)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `app_id` is NUL-terminated and outlives the call.
    if let Err(why) = unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR(app_id.as_ptr())) } {
        crate::log::note("naming the process for the taskbar", &why);
    }
}
