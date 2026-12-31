//! The dock's public face: the shared list of apps, the handle other threads use to change it, and the running
//! window.

use super::*;

/// The dock's pages and the apps it can be resolved against. Shared between the dock's thread and whoever edits it.
pub(super) struct Shared {
    /// The pages, the apps on each, and which one is shown.
    pub(super) file: DockFile,
    /// Every app the dock knows how to launch and draw: the Start menu's shortcuts, Store apps once they are found,
    /// and anything added from outside.
    pub(super) known: Vec<AppEntry>,
    /// The dock file exists but could not be read: it is left alone, and saves go to `dock.new`.
    pub(super) unreadable: bool,
    /// There was no dock file when Rostod started, so the first apps found are put on the dock (once).
    pub(super) fresh: bool,
}

/// What putting an app on another page does to the page it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    /// Leave it on the page it came from too.
    Copy,
    /// Take it off the page it came from.
    Move,
}

/// A way to ask the dock about, and change, its list from any thread.
#[derive(Clone)]
pub struct Handle {
    pub(super) shared: Arc<Mutex<Shared>>,
    pub(super) hwnd: Arc<AtomicIsize>,
}

/// The longest Quit waits for the window to close (milliseconds).
const CLOSE_WAIT_MS: u32 = 3_000;

pub(super) static GLOBAL: OnceLock<Handle> = OnceLock::new();

/// The running dock's handle, if one was started.
pub fn global() -> Option<Handle> {
    GLOBAL.get().cloned()
}

impl Handle {
    /// Run `f` on the dock's shared state, under its lock. A thread that panicked while holding the lock left the
    /// state whole (every change is one call into `Dock`), so a poisoned lock is taken as it is: giving up on it
    /// would drop the user's edits without a word.
    pub(super) fn with_shared<R>(&self, f: impl FnOnce(&mut Shared) -> R) -> R {
        let mut shared = self
            .shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut shared)
    }

    /// The dock's preferences.
    pub fn prefs(&self) -> Prefs {
        self.with_shared(|s| s.file.prefs.clone())
    }

    /// Change the dock's preferences.
    pub fn set_prefs(&self, prefs: Prefs) {
        self.edit(|s| {
            let changed = s.file.prefs != prefs;
            s.file.prefs = prefs;
            changed
        });
    }

    /// Whether the app with this key is on the page being shown.
    pub fn docked(&self, key: &str) -> bool {
        self.with_shared(|s| s.file.has(key))
    }

    /// Put an app at the end of the page being shown.
    pub fn add(&self, entry: &AppEntry) {
        self.edit(|s| {
            if !s.known.iter().any(|e| e.key == entry.key) {
                s.known.push(entry.clone());
            }
            let page = s.file.current;
            s.file.add(page, &entry.key)
        });
    }

    /// Put several apps at the end of the page being shown, and save once: a handful of files dropped together is
    /// one change, not one write (with a backup and a flush) for each.
    pub fn add_many(&self, entries: &[AppEntry]) {
        self.edit(|s| {
            let page = s.file.current;
            let mut changed = false;
            for entry in entries {
                if !s.known.iter().any(|e| e.key == entry.key) {
                    s.known.push(entry.clone());
                }
                changed |= s.file.add(page, &entry.key);
            }
            changed
        });
    }

    /// Take an app off the page being shown (it stays on any other page it is on).
    pub fn remove(&self, key: &str) {
        self.edit(|s| {
            let page = s.file.current;
            s.file.remove(page, key)
        });
    }

    /// Show page `page`.
    pub fn switch_to(&self, page: usize) {
        self.edit(|s| {
            let changed = page < s.file.pages.len() && s.file.current != page;
            if changed {
                s.file.current = page;
            }
            changed
        });
    }

    /// Add an empty page and show it.
    /// The name a new page would be given if the user did not choose one.
    pub fn suggested_page_name(&self) -> String {
        self.with_shared(|s| s.file.free_page_name())
    }

    /// Add a page called `name` and show it. Nothing happens if the name is empty or taken.
    pub fn add_page(&self, name: &str) {
        self.edit(|s| s.file.add_page(name).is_some());
    }

    pub fn new_page(&self) {
        self.edit(|s| {
            s.file.new_page();
            true
        });
    }

    /// Put an app on page `page` as well (`Copy`), or instead of the page being shown (`Move`).
    pub fn send_to(&self, key: &str, page: usize, how: Transfer) {
        self.edit(|s| {
            let from = s.file.current;
            if page >= s.file.pages.len() || page == from {
                return false;
            }
            let added = s.file.add(page, key);
            let removed = how == Transfer::Move && s.file.remove(from, key);
            added || removed
        });
    }

    /// Put app `key` in front of or behind app `target` on the page being shown, as a drag along the row asks: it
    /// takes the place `target` has now.
    /// On a first run, put a few standard Windows apps on the dock so it has something to show. Does nothing if
    /// the dock file was already there, or the first page has apps on it. Called once the apps have been found.
    pub(super) fn seed_new_dock(&self) {
        self.edit(|s| {
            if !std::mem::take(&mut s.fresh) || s.unreadable {
                return false;
            }
            if s.file.pages.first().is_none_or(|p| !p.apps.is_empty()) {
                return false;
            }
            let mut added = false;
            for key in sources::starter_keys(&s.known) {
                added |= s.file.add(0, &key);
            }
            added
        });
    }

    pub fn reorder(&self, key: &str, target: &str) {
        self.edit(|s| {
            let page = s.file.current;
            let Some(to) = s.file.pages[page].apps.iter().position(|k| k == target) else {
                return false;
            };
            s.file.move_app(page, key, to)
        });
    }

    /// Rename the page being shown.
    pub fn rename_current_page(&self, name: &str) {
        self.edit(|s| {
            let page = s.file.current;
            s.file.rename_page(page, name)
        });
    }

    /// Delete the page being shown, unless it is the only one.
    pub fn delete_current_page(&self) {
        self.edit(|s| {
            let page = s.file.current;
            s.file.delete_page(page)
        });
    }

    /// Every app the dock knows, by name.
    pub fn catalogue(&self) -> Vec<AppEntry> {
        let mut all: Vec<AppEntry> = self.with_shared(|s| s.known.clone());
        all.sort_by(|a, b| a.name_lower.cmp(&b.name_lower));
        all
    }

    /// The pages' names and the shown one's place.
    pub fn pages(&self) -> (Vec<String>, usize) {
        self.with_shared(|s| {
            (
                s.file.pages.iter().map(|t| t.name.clone()).collect(),
                s.file.current,
            )
        })
    }

    /// Have the window start, restart or drop its wait before going back to the first page, as the page shown
    /// and the preference now say.
    pub(super) fn home_later(&self) {
        self.post(WM_HOME_LATER);
    }

    /// Change the file under the lock; if `change` says it did, save it and have the window draw again.
    fn edit(&self, change: impl FnOnce(&mut Shared) -> bool) {
        let changed = self.with_shared(|s| {
            let changed = change(s);
            if changed {
                store::save_file(&s.file, s.unreadable);
            }
            changed
        });
        if changed {
            self.poke();
            self.home_later();
        }
    }

    /// Bring the dock forward: out of hiding, with its page menu open (what the shortcut does).
    pub fn summon(&self) {
        self.post(WM_SUMMON);
    }

    /// Throw the cached icons away and draw every one again from the shell.
    pub fn refresh_icons(&self) {
        icons::clear();
        self.post(WM_FRESH_ICONS);
    }

    /// The desktop picture may have changed (heard from a watched folder): look at what is behind the dock again.
    pub(super) fn wallpaper_changed(&self) {
        self.post(WM_WALL_CHANGED);
    }

    /// Close the dock's window and wait until it is gone, so what it reserved on the screen is given back.
    pub fn close(&self) {
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            // SAFETY: `hwnd` is the dock's own window, which stays valid until it is destroyed (the handle is
            // cleared then). `WM_CLOSE` carries no pointers, and the window's thread handles it. The wait is
            // bounded, so a window thread that is stuck cannot keep Quit from ending the program.
            unsafe {
                let target = HWND(hwnd as *mut _);
                let answered = SendMessageTimeoutW(
                    target,
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    CLOSE_WAIT_MS,
                    None,
                );
                if answered.0 == 0 {
                    // Not answered in time: ask without waiting, and let the program end.
                    let _ = PostMessageW(Some(target), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    /// Ask the window to draw again.
    pub(super) fn poke(&self) {
        self.post(WM_SPEC);
        // Before the window exists it draws once it is up.
    }

    /// Post `message` (one that carries no data) to the dock's window; nothing happens before the window exists
    /// or after it is gone.
    fn post(&self, message: u32) {
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            // SAFETY: `hwnd` was stored from the dock's own window and is zeroed when that window is destroyed.
            // `PostMessageW` may be called from any thread, and the message carries no pointers.
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), message, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// The running dock window. Dropping it closes the window.
pub struct Dock {
    handle: Handle,
}

impl Dock {
    /// Start the window's thread; the dock shows as soon as it is up.
    pub fn start() -> Dock {
        let fresh = store::list_path().is_some_and(|p| !p.exists());
        let (file, unreadable) = store::load_file();
        let handle = Handle {
            shared: Arc::new(Mutex::new(Shared {
                file,
                known: Vec::new(),
                unreadable,
                fresh,
            })),
            hwnd: Arc::new(AtomicIsize::new(0)),
        };
        let _ = GLOBAL.set(handle.clone());
        if unreadable {
            let why = "the file exists but could not be read";
            log::note("reading the dock", &why);
            notice::show(format!(
                "Rostod could not read your saved pages and apps ({why}).\n\nThe file has been left as it is, and \
                 what you change now is kept in a file called dock.new beside it."
            ));
        }
        let thread_handle = handle.clone();
        if let Err(why) = std::thread::Builder::new()
            .name("rostod-dock".into())
            .spawn(move || run(thread_handle))
        {
            log::note("starting the dock's window", &why);
            notice::show(format!("Rostod could not start its dock ({why})."));
        }
        Dock { handle }
    }

    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }
}

impl Drop for Dock {
    /// Closes the window and waits (for a little while) until it is gone, so that what it reserved on the screen is
    /// given back before the program ends.
    fn drop(&mut self) {
        self.handle.close();
    }
}
