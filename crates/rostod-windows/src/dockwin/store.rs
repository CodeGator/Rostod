//! The dock file on disk: where it lives, reading it without ever mistaking an unreadable file for a new one, and
//! saving it so that a failure is noticed.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

use rostod_core::dock::{self as list_file, Dock as DockFile};

use crate::log;
use crate::notice;
use crate::paths;

pub(super) fn list_path() -> Option<std::path::PathBuf> {
    Some(paths::roaming_dir()?.join("dock"))
}

/// The saved dock, and whether the file was there but could not be read.
///
/// A file that is missing is a fresh dock. One that exists but will not open (a sharing violation from a
/// scanner or sync tool, a bad sector) must never be taken for a fresh one: the next save would replace the
/// user's pages with an empty list.
pub(super) fn load_file() -> (DockFile, bool) {
    match list_path() {
        Some(path) => read_file(&path),
        None => (DockFile::default(), false),
    }
}

fn read_file(path: &std::path::Path) -> (DockFile, bool) {
    match std::fs::read(path) {
        Ok(bytes) => (list_file::parse(&String::from_utf8_lossy(&bytes)), false),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (DockFile::default(), false),
        Err(_) => (DockFile::default(), true),
    }
}

/// Where a save goes: the file itself, or `dock.new` while the real one is unreadable, so it is left alone.
pub(super) fn save_path(unreadable: bool) -> Option<std::path::PathBuf> {
    let path = list_path()?;
    Some(if unreadable {
        path.with_extension("new")
    } else {
        path
    })
}

/// Keep the file about to be replaced as `dock.bak` (and, once per version, `dock.<version>.bak`), in the
/// local folder, so a bad write can be undone by copying one back.
pub(super) fn back_up(path: &std::path::Path) -> std::io::Result<()> {
    if !path.is_file() {
        return Ok(());
    }
    let Some(dir) = paths::local_dir() else {
        return Ok(());
    };
    std::fs::create_dir_all(&dir)?;
    std::fs::copy(path, dir.join("dock.bak"))?;
    let versioned = dir.join(format!("dock.{}.bak", env!("CARGO_PKG_VERSION")));
    if !versioned.exists() {
        std::fs::copy(path, versioned)?;
    }
    Ok(())
}

/// Whether the last save failed, so the user is told once when saving stops working, not at every change after.
pub(super) static SAVE_FAILED: AtomicBool = AtomicBool::new(false);

pub(super) fn save_file(file: &DockFile, unreadable: bool) {
    let Some(path) = save_path(unreadable) else {
        return;
    };
    match write_file(&path, file, unreadable) {
        Ok(()) => SAVE_FAILED.store(false, Ordering::Relaxed),
        Err(why) => {
            log::note("saving the dock", &why);
            if !SAVE_FAILED.swap(true, Ordering::Relaxed) {
                notice::show(format!(
                    "Rostod could not save your pages and apps ({why}).\n\nWhat you change now will be lost when \
                     Rostod closes. It will try again at your next change."
                ));
            }
        }
    }
}

pub(super) fn write_file(
    path: &std::path::Path,
    file: &DockFile,
    unreadable: bool,
) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // The copy is a courtesy: a full or locked local folder must not stop the real file being saved.
    if !unreadable {
        if let Err(why) = back_up(path) {
            log::note("backing up the dock", &why);
        }
    }
    // Written beside the file and moved over it, so a crash cannot leave half a file.
    // The data reaches the disk before the rename does: otherwise a power cut could leave the real file empty.
    let temp = path.with_extension("tmp");
    let mut written = std::fs::File::create(&temp)?;
    written.write_all(list_file::render(file).as_bytes())?;
    written.sync_all()?;
    drop(written);
    std::fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rostod-store-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_missing_file_is_a_fresh_dock_and_not_a_problem() {
        let dir = scratch("missing");
        assert_eq!(read_file(&dir.join("dock")), (DockFile::default(), false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_saved_dock_is_read_back() {
        let dir = scratch("roundtrip");
        let mut dock = DockFile::default();
        dock.new_page();
        assert!(dock.add(1, "apps:Calc!App"));
        let file = dir.join("dock");
        write_file(&file, &dock, true).unwrap();
        assert_eq!(read_file(&file), (dock, false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_with_bad_bytes_is_read_as_far_as_it_makes_sense() {
        let dir = scratch("bytes");
        let file = dir.join("dock");
        // the page and the app are fine; the line between them is not text
        std::fs::write(&file, b"page=Music\n\xFF\xFE\x80\napp=keep\n").unwrap();
        let (dock, unreadable) = read_file(&file);
        assert!(!unreadable, "bad bytes are not an unreadable file");
        assert_eq!(dock.pages[1].name, "Music");
        assert_eq!(dock.pages[1].apps, ["keep"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_taken_for_a_new_one() {
        let dir = scratch("unreadable");
        // a folder where the file should be: it exists, and it will not open as a file
        let file = dir.join("dock");
        std::fs::create_dir(&file).unwrap();
        let (dock, unreadable) = read_file(&file);
        assert!(unreadable);
        assert_eq!(dock, DockFile::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_says_when_it_fails_and_leaves_no_half_file() {
        let dir = std::env::temp_dir().join(format!("rostod-save-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = DockFile::default();

        // `unreadable` keeps the test out of the backup folder, which is the profile's.
        let ok = dir.join("dock");
        write_file(&ok, &file, true).expect("a folder that can be made");
        assert!(ok.is_file() && !ok.with_extension("tmp").exists());

        // a file where the folder should be: the save cannot happen, and says so
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, b"x").unwrap();
        assert!(write_file(&blocker.join("dock"), &file, true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_dock_file_is_never_the_save_target() {
        let real = save_path(false).expect("a profile folder");
        let spare = save_path(true).expect("a profile folder");
        assert_eq!(real.file_name().unwrap(), "dock");
        assert_eq!(spare.file_name().unwrap(), "dock.new");
        assert_eq!(real.parent(), spare.parent());
    }
}
