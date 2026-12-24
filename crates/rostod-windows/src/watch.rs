//! Hears when files change in a folder tree, so nothing has to look at it on a timer.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

/// Call `changed` whenever a file or folder under any of `roots` is added, removed, renamed or written.
///
/// One thread per root waits inside the system for a change, so nothing runs while nothing happens. `changed` is
/// called from those threads, often several times for one install, so it should only note that something happened.
/// A root that cannot be watched (it is gone, or the folder will not open) is left out: whoever needs to be sure
/// should still look now and then.
pub fn directories(roots: Vec<PathBuf>, changed: impl Fn() + Send + Sync + 'static) {
    let changed = Arc::new(changed);
    for root in roots {
        let changed = Arc::clone(&changed);
        if let Err(why) = std::thread::Builder::new()
            .name("rostod-watch".into())
            .spawn(move || watch(&root, &*changed))
        {
            crate::log::note("watching a folder", &why);
        }
    }
}

/// How long before a folder that cannot be watched is tried again.
const RETRY: std::time::Duration = std::time::Duration::from_secs(60);

/// Watch `root` for as long as the program runs: when the folder cannot be opened, or the system stops reporting on
/// it (it was deleted, or a drive went away), say so once and try again later, so that a folder that comes back is
/// heard again.
fn watch(root: &Path, changed: &(dyn Fn() + Send + Sync)) {
    let mut said = false;
    let mut listened = false;
    loop {
        match open(root) {
            Some(dir) => {
                said = false;
                // What happened while no one was listening is not known, so a look is asked for.
                if listened {
                    changed();
                }
                listened = true;
                let why = listen(dir, changed);
                // SAFETY: `dir` was opened above and is closed once, here, after `listen` has returned.
                let _ = unsafe { CloseHandle(dir) };
                crate::log::note(
                    "watching a folder",
                    &format_args!("{}: {why}", root.display()),
                );
            }
            None if !said => {
                said = true;
                crate::log::note(
                    "watching a folder",
                    &format_args!("{} could not be opened", root.display()),
                );
            }
            None => {}
        }
        std::thread::sleep(RETRY);
    }
}

/// `root`, opened so that changes under it can be read.
fn open(root: &Path) -> Option<HANDLE> {
    let wide: Vec<u16> = root
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call. `FILE_FLAG_BACKUP_SEMANTICS` is what lets a directory
    // be opened; the caller closes the handle.
    unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .ok()
}

/// Call `changed` for each report of a change in `dir`, until the system stops reporting. Gives why it did.
fn listen(dir: HANDLE, changed: &(dyn Fn() + Send + Sync)) -> windows::core::Error {
    // What changed is not read, only that something did, so the buffer's contents never matter (and when it
    // overflows the call still returns, which is as good a signal). It is `u32`s because the system wants it
    // aligned to a DWORD.
    let mut buffer = [0u32; 1024];
    loop {
        let mut returned = 0u32;
        // SAFETY: `dir` is an open directory handle with `FILE_LIST_DIRECTORY` access, `buffer` is writable for the
        // length given, and with no `OVERLAPPED` the call blocks until it is done, so both outlive it.
        let read = unsafe {
            ReadDirectoryChangesW(
                dir,
                buffer.as_mut_ptr().cast(),
                std::mem::size_of_val(&buffer) as u32,
                true,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE,
                Some(&mut returned),
                None,
                None,
            )
        };
        if let Err(why) = read {
            return why;
        }
        changed();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_new_file_deep_in_the_tree_is_heard() {
        let root = std::env::temp_dir().join(format!("rostod-watch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Vendor")).unwrap();

        let (tx, rx) = mpsc::channel();
        directories(vec![root.clone()], move || {
            let _ = tx.send(());
        });
        // The watcher thread opens the folder on its own time; keep writing until it is listening.
        let mut heard = false;
        for n in 0..50 {
            std::fs::write(root.join("Vendor").join(format!("App{n}.lnk")), b"x").unwrap();
            if rx.recv_timeout(Duration::from_millis(100)).is_ok() {
                heard = true;
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&root);
        assert!(heard, "no change was reported");
    }

    #[test]
    fn a_folder_that_is_not_there_is_left_alone() {
        let (tx, rx) = mpsc::channel();
        directories(
            vec![PathBuf::from(r"C:\no\such\rostod\folder")],
            move || {
                let _ = tx.send(());
            },
        );
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }
}
