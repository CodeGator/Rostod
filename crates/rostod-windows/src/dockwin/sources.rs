//! Keeps the dock's list of apps true to what is installed.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use rostod_core::apps::{self, AppEntry};

use super::Handle;
use crate::watch;

/// How often the Start menu is looked at even when the system has reported nothing.
const SAFETY_POLL: Duration = Duration::from_secs(60);
/// How long the Start menu must be quiet before a burst of changes (an install) is read.
const SETTLE: Duration = Duration::from_millis(1500);
/// How often the Store apps are read again.
const STORE_EVERY: Duration = Duration::from_secs(300);

/// Read the apps now, and keep reading them as they change: the Start menu's folders are watched, and the Store apps
/// are read again every few minutes. Changes reach the dock through `handle`.
pub(super) fn start(handle: &Handle) {
    // The Start menu's shortcuts are quick to read. Store apps take a while, so they join in when found.
    let shortcuts = apps::build_index();
    let mut fingerprint = apps::shortcut_roots_fingerprint();
    let mut shortcut_keys: HashSet<String> = shortcuts.iter().map(|e| e.key.clone()).collect();
    if let Ok(mut shared) = handle.shared.lock() {
        shared.known = shortcuts;
    }
    // Keeps the list of apps true to what is installed. The Start menu's folders are watched, so a change is
    // heard as it happens and nothing runs while there is none; they are also looked at once a minute, in case
    // the system missed one. The Store apps, which are slow to find and have no folder to watch, are read
    // again every few minutes.
    let (heard, changes) = std::sync::mpsc::channel::<()>();
    let notify = heard.clone();
    watch::directories(apps::shortcut_roots(), move || {
        let _ = notify.send(());
    });
    let later = handle.clone();
    std::thread::spawn(move || {
        // Held so the channel stays open even if no folder could be watched.
        let _open = heard;
        let mut store_keys: HashSet<String> = HashSet::new();
        let mut next_store = Instant::now();
        let mut seeded = false;
        loop {
            let mut changed = false;
            let now = apps::shortcut_roots_fingerprint();
            let fresh_shortcuts = (now != fingerprint).then(|| {
                fingerprint = now;
                apps::build_index()
            });
            let fresh_store = (Instant::now() >= next_store).then(|| {
                let list = apps::store_apps();
                next_store = Instant::now() + STORE_EVERY;
                list
            });
            if fresh_shortcuts.is_some() || fresh_store.is_some() {
                if let Ok(mut shared) = later.shared.lock() {
                    if let Some(list) = fresh_shortcuts {
                        replace_source(&mut shared.known, &mut shortcut_keys, list);
                        changed = true;
                    }
                    if let Some(list) = fresh_store {
                        replace_source(&mut shared.known, &mut store_keys, list);
                        changed = true;
                    }
                }
            }
            if changed {
                later.poke();
            }
            // The first pass has read both the shortcuts and the Store apps: the dock can be given its starters.
            if !seeded {
                seeded = true;
                later.seed_new_dock();
            }
            let wait = next_store
                .saturating_duration_since(Instant::now())
                .min(SAFETY_POLL);
            if changes.recv_timeout(wait).is_ok() {
                // An install writes many files: wait until it has been quiet for a moment.
                while changes.recv_timeout(SETTLE).is_ok() {}
            }
        }
    });
}

/// The standard Windows apps a new dock starts with, in this order (matched by name, any that are missing are
/// skipped).
const STARTERS: [&str; 7] = [
    "file explorer",
    "microsoft edge",
    "notepad",
    "calculator",
    "paint",
    "snipping tool",
    "settings",
];

/// The keys of the starter apps among `known`.
pub(super) fn starter_keys(known: &[AppEntry]) -> Vec<String> {
    STARTERS
        .iter()
        .filter_map(|name| known.iter().find(|e| e.name_lower == *name))
        .map(|e| e.key.clone())
        .collect()
}

/// Swap what one source (the Start menu's shortcuts, or the Store apps) gave before for what it gives now. `keys` are
/// the keys that source gave last time; anything else in `known` (a dropped file) stays, and an app already there
/// is not added twice.
fn replace_source(known: &mut Vec<AppEntry>, keys: &mut HashSet<String>, fresh: Vec<AppEntry>) {
    known.retain(|e| !keys.contains(&e.key));
    *keys = fresh.iter().map(|e| e.key.clone()).collect();
    let mut have: HashSet<String> = known.iter().map(|e| e.key.clone()).collect();
    for app in fresh {
        if have.insert(app.key.clone()) {
            known.push(app);
        }
    }
}

#[cfg(test)]
mod tests {
    use rostod_core::apps::Target;

    use super::*;

    fn app(key: &str) -> AppEntry {
        AppEntry {
            name: key.to_string(),
            name_lower: key.to_string(),
            key: key.to_string(),
            folder: None,
            target: Target::Aumid(key.to_string()),
        }
    }

    #[test]
    fn a_new_dock_starts_with_the_standard_apps_that_are_installed() {
        let mut calc = app("c");
        calc.name_lower = "calculator".into();
        let mut edge = app("e");
        edge.name_lower = "microsoft edge".into();
        let other = app("x");
        let keys = starter_keys(&[other, calc, edge]);
        assert_eq!(
            keys,
            ["e", "c"],
            "in the starters' order, strangers left out"
        );
        assert!(starter_keys(&[app("x")]).is_empty());
    }

    #[test]
    fn a_source_re_read_replaces_only_its_own_apps() {
        let mut known = vec![app("old"), app("kept"), app("dropped")];
        let mut keys: HashSet<String> = ["old".to_string(), "kept".to_string()].into();
        replace_source(&mut known, &mut keys, vec![app("kept"), app("new")]);
        let names: Vec<&str> = known.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(
            names,
            ["dropped", "kept", "new"],
            "`old` went, a dropped app stayed"
        );
        assert!(keys.contains("new") && !keys.contains("old"));
        // an app another source already has is not listed twice
        let mut other: HashSet<String> = HashSet::new();
        replace_source(&mut known, &mut other, vec![app("new"), app("extra")]);
        assert_eq!(known.iter().filter(|e| e.key == "new").count(), 1);
        assert!(known.iter().any(|e| e.key == "extra"));
    }
}
