//! The dock's menus and what a click does: the page menu, the dock's menu, an app's menu and the pickers.

use super::*;

/// Menu ids for the launcher's menu; a page's is `PAGE_BASE` and its place.
pub(super) const PAGE_BASE: u32 = 100;
pub(super) const NEW_PAGE: u32 = 1;
pub(super) const DELETE_PAGE: u32 = 2;
pub(super) const REMOVE_APP: u32 = 1;

/// Say so, in the log and to the user, if something they asked for could not be done.
pub(super) fn report(what: &str, result: Result<(), context::ShellError>) {
    if let Err(why) = result {
        log::note(what, &why);
        notice::show(why.to_string());
    }
}

/// A click on item `item`: the launcher opens the page menu, the button the dock's menu, an arrow moves along the
/// apps, and an app starts.
pub(super) fn activate(hwnd: HWND, item: usize) {
    match slot_at(item) {
        Some(Slot::Launcher) => page_menu(),
        Some(Slot::Menu) => dock_menu(),
        Some(Slot::App(_)) => {
            if let Some(entry) = entry_at(item) {
                // an app still starting is not started again by a second click
                if STATE.with(|s| {
                    s.borrow()
                        .as_ref()
                        .is_some_and(|st| st.launching.contains_key(&entry.key))
                }) {
                    return;
                }
                // an app already open comes forward rather than starting again
                if running::focus(&entry) {
                    return_home_later();
                    return;
                }
                let started = context::launch(&entry);
                let ok = started.is_ok();
                report("starting an app", started);
                if ok {
                    motion::begin_hop(hwnd, &entry.key);
                }
                return_home_later();
            }
        }
        _ => {}
    }
}

/// After an app is started from a page other than the first, go back to the first one minute later (if the preference
/// is on). Each start begins the minute again, so only the last one's timer acts.
fn return_home_later() {
    static LATEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let Some(handle) = global() else {
        return;
    };
    let (wanted, page) = handle.with_shared(|s| (s.file.prefs.return_home, s.file.current));
    if !wanted || page == 0 {
        return;
    }
    let mine = LATEST.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(
            rostod_core::dock::RETURN_HOME_SECS,
        ));
        if LATEST.load(std::sync::atomic::Ordering::SeqCst) == mine
            && handle.with_shared(|s| s.file.prefs.return_home)
        {
            handle.switch_to(0);
        }
    });
}

/// What a menu for item `item` needs: where to rise from, the scale, the work area and the dock's handle.
pub(super) fn menu_context(item: usize) -> Option<(Anchor, f32, WorkArea, Handle)> {
    STATE.with(|s| {
        let s = s.borrow();
        let state = s.as_ref()?;
        let layout = state.layout.as_ref()?;
        let place = state.placed?;
        let spot = *layout.frame(&state.scales).icons.get(item)?;
        // centred on the icon, a little clear of it: above it for a dock at the bottom, below it at the top
        let gap = 6.0 * layout.scale;
        let x = state.origin.0 + (spot.x + spot.size / 2.0) as i32;
        let anchor = if layout.flip {
            Anchor {
                at: (
                    x,
                    state.origin.1 + (layout.plate_y + layout.plate_h + gap) as i32,
                ),
                below: true,
            }
        } else {
            Anchor {
                at: (x, state.origin.1 + (spot.foot - spot.size - gap) as i32),
                below: false,
            }
        };
        Some((anchor, place.scale, place.work, state.handle.clone()))
    })
}

/// The places of the pages as a menu lists them: the first page (Dock) at the top, the rest A to Z whatever the case.
/// A menu item still carries the page's own place, so the order shown is only the order shown.
pub(super) fn menu_order(names: &[String]) -> Vec<usize> {
    let mut rest: Vec<usize> = (1..names.len()).collect();
    rest.sort_by_key(|&i| (names[i].to_lowercase(), i));
    (0..names.len().min(1)).chain(rest).collect()
}

/// The launcher's menu: the pages, with the shown one checked. Making and deleting them is in the dock menu.
pub(super) fn page_menu() {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Launcher)) else {
        return;
    };
    let (names, current) = handle.pages();
    let items: Vec<Item> = menu_order(&names)
        .into_iter()
        .map(|i| Item::new(PAGE_BASE + i as u32, names[i].clone()).checked(i == current))
        .collect();
    dockmenu::show(dockmenu::Request {
        items,
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| {
            if id >= PAGE_BASE {
                handle.switch_to((id - PAGE_BASE) as usize);
            }
        }),
    });
}

pub(super) const ADD_APP: u32 = 3;
pub(super) const RENAME_PAGE: u32 = 4;
pub(super) const PREFERENCES: u32 = 5;
pub(super) const USER_GUIDE: u32 = 6;
pub(super) const CHECK_UPDATES: u32 = 8;
pub(super) const ABOUT: u32 = 7;
pub(super) const APP_BASE: u32 = 1000;
/// Most apps shown in one menu; more go on to a "More" row, since a menu does not scroll.
pub(super) const PER_MENU: usize = 22;

/// The menu button's menu (and the dock's, by right-click): add an app, make or delete a page.
pub(super) fn dock_menu() {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    // the first page, Dock, can be neither renamed nor deleted
    let (_, current) = handle.pages();
    dockmenu::show(dockmenu::Request {
        items: vec![
            Item::new(ADD_APP, "Add app\u{2026}"),
            Item::separator(),
            Item::new(NEW_PAGE, "New page\u{2026}"),
            Item::new(RENAME_PAGE, "Rename page\u{2026}").enabled(current > 0),
            Item::new(DELETE_PAGE, "Delete this page").enabled(current > 0),
            Item::separator(),
            Item::new(PREFERENCES, "Preferences\u{2026}"),
            Item::new(CHECK_UPDATES, "Check for updates\u{2026}"),
            Item::new(USER_GUIDE, "User guide\u{2026}"),
            Item::new(ABOUT, "About Rostod\u{2026}"),
        ],
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| match id {
            ADD_APP => letter_menu(),
            NEW_PAGE => new_page(),
            RENAME_PAGE => rename_page(),
            DELETE_PAGE => handle.delete_current_page(),
            PREFERENCES => preferences(),
            CHECK_UPDATES => updates_menu(),
            USER_GUIDE => guide_menu(),
            ABOUT => about_menu(),
            _ => {}
        }),
    });
}

/// Check for updates: the window asks GitHub for the latest release, centred on the screen the dock is on.
pub(super) fn updates_menu() {
    let Some((_, scale, work, _)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    dockupdate::show(dockupdate::Request { scale, work });
}

/// The user guide, centred on the screen the dock is on.
pub(super) fn guide_menu() {
    let Some((_, scale, work, _)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    dockguide::show(dockguide::Request { scale, work });
}

/// About Rostod: the tabbed dialog, centred on the screen the dock is on.
pub(super) fn about_menu() {
    let Some((_, scale, work, _)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    dockabout::show(dockabout::Request { scale, work });
}

/// Open the preferences box. Its changes are applied as they are made.
pub(super) fn preferences() {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    dockprefs::show(dockprefs::Request {
        prefs: handle.prefs(),
        scale,
        anchor,
        work,
        on_change: Box::new(move |prefs| {
            // the shortcut is made now, so the box can say at once whether it took
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    sync_hotkey(state, &prefs.hotkey);
                }
            });
            handle.set_prefs(prefs);
        }),
    });
}

/// Ask for the name of a page to add. Esc adds nothing.
pub(super) fn new_page() {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    dockinput::show(dockinput::Request {
        title: "New page".to_string(),
        initial: handle.suggested_page_name(),
        max: list_file::MAX_NAME,
        scale,
        anchor,
        work,
        on_done: Box::new(move |name| handle.add_page(&name)),
    });
}

/// Ask for the shown page's new name.
pub(super) fn rename_page() {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    let (names, current) = handle.pages();
    dockinput::show(dockinput::Request {
        title: "Rename page".to_string(),
        initial: names.get(current).cloned().unwrap_or_default(),
        max: list_file::MAX_NAME,
        scale,
        anchor,
        work,
        on_done: Box::new(move |name| handle.rename_current_page(&name)),
    });
}

/// The letter an app is filed under: its first letter or digit, upper case; digits and the rest under `#`.
pub(super) fn letter_of(name: &str) -> char {
    name.chars().find(|c| c.is_alphanumeric()).map_or('#', |c| {
        let c = c.to_uppercase().next().unwrap_or(c);
        if c.is_alphabetic() {
            c
        } else {
            '#'
        }
    })
}

/// Step one of adding an app: the letters that have apps.
pub(super) fn letter_menu() {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    let mut letters: Vec<char> = handle
        .catalogue()
        .iter()
        .map(|e| letter_of(&e.name))
        .collect();
    letters.sort_unstable();
    letters.dedup();
    if letters.is_empty() {
        return;
    }
    // a menu is one column, so more than a screenful of letters would not fit: show them as ranges
    let items: Vec<Item> = letters
        .iter()
        .map(|&c| Item::new(c as u32, c.to_string()))
        .collect();
    dockmenu::show(dockmenu::Request {
        items,
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| {
            if let Some(c) = char::from_u32(id) {
                app_menu_for(c, 0);
            }
        }),
    });
}

/// Step two: the apps under `letter`, `from` the n-th, with a tick on those already on this page.
pub(super) fn app_menu_for(letter: char, from: usize) {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    let apps: Vec<AppEntry> = handle
        .catalogue()
        .into_iter()
        .filter(|e| letter_of(&e.name) == letter)
        .collect();
    let rest = apps.len().saturating_sub(from + PER_MENU);
    let shown: Vec<AppEntry> = apps.iter().skip(from).take(PER_MENU).cloned().collect();
    let mut items: Vec<Item> = shown
        .iter()
        .enumerate()
        .map(|(i, e)| {
            Item::new(APP_BASE + i as u32, e.name.clone())
                .checked(handle.docked(&e.key))
                .icon(icons::pixels(e).map(std::sync::Arc::new))
        })
        .collect();
    if rest > 0 {
        items.push(Item::separator());
        items.push(Item::new(1, format!("More ({rest})\u{2026}")));
    }
    dockmenu::show(dockmenu::Request {
        items,
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| {
            if id == 1 {
                app_menu_for(letter, from + PER_MENU);
            } else if let Some(entry) = shown.get(id.wrapping_sub(APP_BASE) as usize) {
                handle.add(entry);
            }
        }),
    });
}

pub(super) const COPY_APP: u32 = 2;
pub(super) const MOVE_APP: u32 = 3;
pub(super) const RUN_ADMIN: u32 = 4;
pub(super) const OPEN_LOCATION: u32 = 5;

/// The right-click menu of a docked app: take it off the page, or send it to another.
pub(super) fn app_menu(item: usize) {
    let Some((anchor, scale, work, handle)) = menu_context(item) else {
        return;
    };
    let Some(entry) = entry_at(item) else {
        return;
    };
    let (names, current) = handle.pages();
    let others = names.len() > 1;
    let mut items = vec![
        Item::new(MOVE_APP, "Move to page\u{2026}").enabled(others),
        Item::new(COPY_APP, "Copy to page\u{2026}").enabled(others),
        Item::separator(),
        Item::new(REMOVE_APP, "Remove from this page"),
        Item::separator(),
    ];
    // a shortcut can be run elevated and shown in its folder; a Store app cannot
    if matches!(entry.target, Target::Shortcut(_)) {
        items.push(Item::new(RUN_ADMIN, "Run as administrator"));
        items.push(Item::new(OPEN_LOCATION, "Open file location"));
    }
    dockmenu::show(dockmenu::Request {
        items,
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| match id {
            REMOVE_APP => handle.remove(&entry.key),
            RUN_ADMIN => report(
                "starting an app as administrator",
                context::run_as_admin(&entry),
            ),
            OPEN_LOCATION => report("opening an app's folder", context::open_location(&entry)),
            MOVE_APP => page_picker(entry, names, current, Transfer::Move),
            COPY_APP => page_picker(entry, names, current, Transfer::Copy),
            _ => {}
        }),
    });
}

/// Step two of moving or copying an app: which page.
pub(super) fn page_picker(entry: AppEntry, names: Vec<String>, current: usize, how: Transfer) {
    let Some((anchor, scale, work, handle)) = menu_context(item_of(Slot::Menu)) else {
        return;
    };
    let items: Vec<Item> = menu_order(&names)
        .into_iter()
        .filter(|&i| i != current)
        .map(|i| Item::new(PAGE_BASE + i as u32, names[i].clone()))
        .collect();
    dockmenu::show(dockmenu::Request {
        items,
        scale,
        anchor,
        work,
        on_pick: Box::new(move |id| {
            if id >= PAGE_BASE {
                handle.send_to(&entry.key, (id - PAGE_BASE) as usize, how);
            }
        }),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_first_page_leads_and_the_rest_are_sorted_whatever_the_case() {
        let pages = names(&["Dock", "work", "Creative", "Zoo", "apps", "Music"]);
        let shown: Vec<&str> = menu_order(&pages)
            .into_iter()
            .map(|i| pages[i].as_str())
            .collect();
        assert_eq!(shown, ["Dock", "apps", "Creative", "Music", "work", "Zoo"]);
        // a page that would sort above "Dock" does not go above it
        let pages = names(&["Dock", "Aardvark"]);
        assert_eq!(menu_order(&pages), [0, 1]);
        // the places are the pages' own, so a pick still means the right page
        let pages = names(&["Dock", "b", "a"]);
        assert_eq!(menu_order(&pages), [0, 2, 1]);
    }

    #[test]
    fn a_dock_with_no_pages_or_one_has_nothing_to_sort() {
        assert!(menu_order(&[]).is_empty());
        assert_eq!(menu_order(&names(&["Dock"])), [0]);
    }
}
