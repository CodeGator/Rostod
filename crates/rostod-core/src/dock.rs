//! The dock's own pages and the apps on each, kept apart from Windows' Start pins.
//!
//! ```text
//! current=Software
//! page=Software
//! app=<key>
//! app=<key>
//! page=Music
//! app=<key>
//! ```
//!
//! and, anywhere, the dock's preferences: `width=60` (the most of the screen's width it takes, in percent) and
//! `edge=bottom` (or `top`), `autohide=1` to tuck the dock away until the pointer goes to its edge, and `reserve=1` to keep other windows
//! clear of it, `returnhome=1` to go back to the first page a minute after an app is started from another, `monitor=primary` (or `device:\\.\DISPLAY2`) and `hotkey=ctrl+alt+space` (empty for none).
//!
//! Keys are the same ones the rest of Rostod uses (a shortcut's path, or `apps:` and an AppUserModelID for a
//! packaged app). An app may be on any number of pages. Anything else in the file is ignored, so a later version
//! can add lines without breaking this one. A file from before pages existed (`app=` lines and no `page=`) becomes
//! one page named [`FIRST_PAGE`].

/// The shortcut that summons the dock, in the form the file keeps it.
pub const DEFAULT_HOTKEY: &str = "ctrl+alt+space";

/// Which display the dock sits on.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum MonitorChoice {
    #[default]
    Primary,
    /// The display under the mouse pointer.
    Cursor,
    /// A specific display, by its `\\.\DISPLAY1` device name.
    Device(String),
}

impl MonitorChoice {
    /// How the dock file spells this choice (`primary`, `cursor`, `device:\\.\DISPLAY2`).
    pub fn to_text(&self) -> String {
        match self {
            MonitorChoice::Primary => "primary".to_string(),
            MonitorChoice::Cursor => "cursor".to_string(),
            MonitorChoice::Device(device) => format!("device:{device}"),
        }
    }

    pub fn parse(text: &str) -> Self {
        let text = text.trim();
        if text == "cursor" {
            return MonitorChoice::Cursor;
        }
        if let Some(device) = text.strip_prefix("device:") {
            return MonitorChoice::Device(device.to_string());
        }
        MonitorChoice::Primary
    }
}

/// The longest a page's name can be, in characters.
pub const MAX_NAME: usize = 28;

/// Which edge of the monitor the dock sits on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edge {
    Top,
    #[default]
    Bottom,
}

/// How the dock looks and where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// The most of the work area's width the dock takes, in percent: [`MIN_WIDTH`] to [`MAX_WIDTH`].
    pub width: u32,
    pub edge: Edge,
    /// Whether the dock hides itself, leaving a handle at the screen's edge, until the pointer goes there.
    pub auto_hide: bool,
    /// Whether the dock reserves its strip of the screen, so maximised windows stop short of it. (Not while it
    /// hides itself, which is when it takes no room.)
    pub reserve: bool,
    /// Which display the dock sits on.
    pub monitor: MonitorChoice,
    /// The global shortcut that brings the dock up (`ctrl+alt+space`), or empty for none.
    pub hotkey: String,
    /// Whether the dock goes back to the first page [`RETURN_HOME_SECS`] after an app is started from another page.
    pub return_home: bool,
}

/// How long after an app is started from another page the dock goes back to the first.
pub const RETURN_HOME_SECS: u64 = 60;

/// The narrowest and widest the dock may be allowed, in percent of the work area, and the step a slider moves in.
pub const MIN_WIDTH: u32 = 30;
pub const MAX_WIDTH: u32 = 100;
pub const WIDTH_STEP: u32 = 5;

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            width: 60,
            edge: Edge::Bottom,
            auto_hide: false,
            reserve: false,
            monitor: MonitorChoice::Primary,
            hotkey: DEFAULT_HOTKEY.to_string(),
            return_home: true,
        }
    }
}

impl Prefs {
    /// `width` held to the allowed range and to whole steps.
    pub fn clamp_width(width: u32) -> u32 {
        let stepped = width.saturating_add(WIDTH_STEP / 2) / WIDTH_STEP * WIDTH_STEP;
        stepped.clamp(MIN_WIDTH, MAX_WIDTH)
    }
}

/// A page name as it is kept: control characters dropped, trimmed, at most [`MAX_NAME`] characters.
fn clean_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_NAME)
        .collect();
    name.trim_end().to_string()
}

/// The default page: always there, always first, always called this, and it can be neither renamed nor deleted.
/// A new dock starts with it, and an old flat list is put on it.
pub const FIRST_PAGE: &str = "Dock";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub name: String,
    /// App keys, in dock order, each once.
    pub apps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dock {
    /// Always at least one.
    pub pages: Vec<Page>,
    /// The page being shown: an index into `pages`.
    pub current: usize,
    pub prefs: Prefs,
}

impl Default for Dock {
    fn default() -> Self {
        Dock {
            pages: vec![Page {
                name: FIRST_PAGE.to_string(),
                apps: Vec::new(),
            }],
            current: 0,
            prefs: Prefs::default(),
        }
    }
}

impl Dock {
    pub fn current_page(&self) -> &Page {
        &self.pages[self.current.min(self.pages.len() - 1)]
    }

    /// Whether the shown page has this app.
    #[must_use]
    pub fn has(&self, key: &str) -> bool {
        self.current_page().apps.iter().any(|k| k == key)
    }

    /// Put an app at the end of page `page`. False if it was there already.
    #[must_use = "false means nothing changed, so there is nothing to save"]
    pub fn add(&mut self, page: usize, key: &str) -> bool {
        let Some(page) = self.pages.get_mut(page) else {
            return false;
        };
        if page.apps.iter().any(|k| k == key) {
            return false;
        }
        page.apps.push(key.to_string());
        true
    }

    /// Take an app off page `page`. False if it was not there.
    #[must_use = "false means nothing changed, so there is nothing to save"]
    pub fn remove(&mut self, page: usize, key: &str) -> bool {
        let Some(page) = self.pages.get_mut(page) else {
            return false;
        };
        let before = page.apps.len();
        page.apps.retain(|k| k != key);
        page.apps.len() != before
    }

    /// Move app `key` on page `page` to where index `to` is in the list as it stands: the app that is there
    /// moves along to make room, so an app dragged right lands after the one it was dropped on, and one dragged left
    /// lands before it. False (and no change) if the page or app is not there, or it would not move.
    #[must_use = "false means nothing changed, so there is nothing to save"]
    pub fn move_app(&mut self, page: usize, key: &str, to: usize) -> bool {
        let Some(page) = self.pages.get_mut(page) else {
            return false;
        };
        let Some(from) = page.apps.iter().position(|k| k == key) else {
            return false;
        };
        let to = to.min(page.apps.len() - 1);
        if to == from {
            return false;
        }
        let app = page.apps.remove(from);
        page.apps.insert(to, app);
        true
    }

    /// A name for a new page that is not taken: "Page 2", "Page 3" and so on.
    pub fn free_page_name(&self) -> String {
        let mut n = self.pages.len() + 1;
        loop {
            let name = format!("Page {n}");
            if !self.pages.iter().any(|t| t.name == name) {
                return name;
            }
            n += 1;
        }
    }

    /// Add an empty page with a name that is not taken, show it, and say where it is.
    pub fn new_page(&mut self) -> usize {
        let name = self.free_page_name();
        self.push_page(name)
    }

    fn push_page(&mut self, name: String) -> usize {
        self.pages.push(Page {
            name,
            apps: Vec::new(),
        });
        self.current = self.pages.len() - 1;
        self.current
    }

    /// Add an empty page called `name` (cleaned as a rename's is), show it, and say where it is. None (and no
    /// change) if that leaves no name, or another page has it.
    #[must_use = "None means nothing changed, so there is nothing to save"]
    pub fn add_page(&mut self, name: &str) -> Option<usize> {
        let name = clean_name(name);
        if name.is_empty() || self.pages.iter().any(|p| p.name == name) {
            return None;
        }
        Some(self.push_page(name))
    }

    /// Give page `page` a new name (not the first, which is always [`FIRST_PAGE`]): trimmed, with control characters dropped, at most [`MAX_NAME`] characters.
    /// False (and no change) if that leaves nothing, the page is not there, another page has the name, or the
    /// name is the one it has.
    #[must_use = "false means nothing changed, so there is nothing to save"]
    pub fn rename_page(&mut self, page: usize, name: &str) -> bool {
        let name = clean_name(name);
        if name.is_empty()
            || page == 0
            || page >= self.pages.len()
            || self.pages[page].name == name
            || self.pages.iter().any(|p| p.name == name)
        {
            return false;
        }
        self.pages[page].name = name;
        true
    }

    /// Delete page `page`; the first cannot be deleted. The page shown stays the same one where it can, and
    /// otherwise the one before.
    #[must_use = "false means nothing changed, so there is nothing to save"]
    pub fn delete_page(&mut self, page: usize) -> bool {
        if page == 0 || page >= self.pages.len() {
            return false;
        }
        self.pages.remove(page);
        if self.current > page || self.current >= self.pages.len() {
            self.current = self.current.saturating_sub(1);
        }
        true
    }
}

/// The dock described by `text`.
pub fn parse(text: &str) -> Dock {
    let mut pages: Vec<Page> = Vec::new();
    let mut current_name: Option<String> = None;
    let mut prefs = Prefs::default();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(width) = line.strip_prefix("width=") {
            if let Ok(width) = width.trim().parse::<u32>() {
                prefs.width = Prefs::clamp_width(width);
            }
        } else if let Some(on) = line.strip_prefix("reserve=") {
            prefs.reserve = on.trim() == "1";
        } else if let Some(on) = line.strip_prefix("autohide=") {
            prefs.auto_hide = on.trim() == "1";
        } else if let Some(on) = line.strip_prefix("returnhome=") {
            prefs.return_home = on.trim() == "1";
        } else if let Some(choice) = line.strip_prefix("monitor=") {
            prefs.monitor = MonitorChoice::parse(choice);
        } else if let Some(keys) = line.strip_prefix("hotkey=") {
            prefs.hotkey = keys.trim().to_ascii_lowercase();
        } else if let Some(edge) = line.strip_prefix("edge=") {
            match edge.trim() {
                "top" => prefs.edge = Edge::Top,
                "bottom" => prefs.edge = Edge::Bottom,
                _ => {}
            }
        } else if let Some(name) = line.strip_prefix("current=") {
            current_name = Some(name.to_string());
        } else if let Some(name) = line
            .strip_prefix("page=")
            .or_else(|| line.strip_prefix("tab="))
        {
            if !name.is_empty() && !pages.iter().any(|t| t.name == name) {
                pages.push(Page {
                    name: name.to_string(),
                    apps: Vec::new(),
                });
            }
        } else if let Some(key) = line.strip_prefix("app=") {
            if key.is_empty() {
                continue;
            }
            // Before any `page=` line: an old flat list.
            if pages.is_empty() {
                pages.push(Page {
                    name: FIRST_PAGE.to_string(),
                    apps: Vec::new(),
                });
            }
            let Some(last) = pages.last_mut() else {
                continue;
            };
            if !last.apps.iter().any(|k| k == key) {
                last.apps.push(key.to_string());
            }
        }
    }
    if pages.is_empty() {
        return Dock {
            prefs,
            ..Dock::default()
        };
    }
    // The default page comes first: moved up if the file has it further down, made if it has none.
    match pages.iter().position(|p| p.name == FIRST_PAGE) {
        Some(0) => {}
        Some(at) => {
            let first = pages.remove(at);
            pages.insert(0, first);
        }
        None => pages.insert(
            0,
            Page {
                name: FIRST_PAGE.to_string(),
                apps: Vec::new(),
            },
        ),
    }
    let current = current_name
        .and_then(|name| pages.iter().position(|t| t.name == name))
        .unwrap_or(0);
    Dock {
        pages,
        current,
        prefs,
    }
}

/// The file's text for `dock`.
pub fn render(dock: &Dock) -> String {
    let mut text = String::from("# Rostod dock: pages, and the apps on each in dock order\n");
    text.push_str("current=");
    text.push_str(&dock.current_page().name);
    text.push('\n');
    text.push_str(&format!("width={}\n", dock.prefs.width));
    text.push_str(if dock.prefs.reserve {
        "reserve=1\n"
    } else {
        "reserve=0\n"
    });
    text.push_str(if dock.prefs.auto_hide {
        "autohide=1\n"
    } else {
        "autohide=0\n"
    });
    text.push_str(if dock.prefs.return_home {
        "returnhome=1\n"
    } else {
        "returnhome=0\n"
    });
    text.push_str(match dock.prefs.edge {
        Edge::Top => "edge=top\n",
        Edge::Bottom => "edge=bottom\n",
    });
    text.push_str(&format!("monitor={}\n", dock.prefs.monitor.to_text()));
    text.push_str(&format!("hotkey={}\n", dock.prefs.hotkey));
    for page in &dock.pages {
        text.push_str("page=");
        text.push_str(&page.name);
        text.push('\n');
        for key in &page.apps {
            text.push_str("app=");
            text.push_str(key);
            text.push('\n');
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Dock {
        Dock {
            pages: vec![
                Page {
                    name: FIRST_PAGE.into(),
                    apps: vec![],
                },
                Page {
                    name: "Software".into(),
                    apps: vec![r"C:\a\Code.lnk".into(), "apps:Calc!App".into()],
                },
                Page {
                    name: "Music".into(),
                    apps: vec!["apps:Calc!App".into()],
                },
            ],
            current: 2,
            prefs: Prefs::default(),
        }
    }

    #[test]
    fn pages_round_trip_with_the_current_one_and_an_app_on_two_pages() {
        assert_eq!(parse(&render(&sample())), sample());
    }

    #[test]
    fn an_old_flat_list_becomes_one_tab() {
        let dock = parse("# old\napp=a\napp=b\napp=a\n");
        assert_eq!(dock.pages.len(), 1);
        assert_eq!(dock.pages[0].name, FIRST_PAGE);
        assert_eq!(dock.pages[0].apps, vec!["a", "b"]);
    }

    #[test]
    fn an_empty_or_unreadable_file_is_one_empty_tab() {
        for text in ["", "garbage\n\n# nothing\n", "current=Nope\n"] {
            let dock = parse(text);
            assert_eq!(dock, Dock::default(), "{text:?}");
        }
    }

    #[test]
    fn a_current_page_that_no_longer_exists_falls_back_to_the_first() {
        assert_eq!(parse("current=Gone\ntab=A\ntab=B\n").current, 0);
        assert_eq!(parse("current=B\ntab=A\ntab=B\n").current, 2);
    }

    #[test]
    fn duplicates_unknown_lines_and_crlf_are_tolerated() {
        assert_eq!(
            parse("tab=Old\napp=k\n").pages[1].name,
            "Old",
            "a `tab=` line is a page"
        );
        let dock = parse("future=x\r\ntab=A\r\ntab=A\r\napp=k\r\napp=k\r\napp=\r\n");
        assert_eq!(dock.pages.len(), 2);
        assert_eq!(dock.pages[1].apps, vec!["k"]);
    }

    #[test]
    fn apps_are_added_and_removed_per_tab() {
        let mut dock = sample();
        assert!(dock.add(1, "new"));
        assert!(!dock.add(1, "new"), "once only");
        assert!(dock.remove(1, "new"));
        assert!(!dock.remove(1, "new"));
        // taking it off one page leaves it on the other
        assert!(dock.remove(1, "apps:Calc!App"));
        assert!(
            dock.has("apps:Calc!App"),
            "still on Music, the current page"
        );
        assert!(!dock.add(9, "x") && !dock.remove(9, "x"));
    }

    #[test]
    fn preferences_round_trip_and_are_kept_to_their_range() {
        let mut dock = sample();
        dock.prefs = Prefs {
            width: 45,
            edge: Edge::Top,
            auto_hide: true,
            reserve: true,
            monitor: MonitorChoice::Device(r"\\.\DISPLAY2".to_string()),
            hotkey: "ctrl+shift+d".to_string(),
            return_home: false,
        };
        assert_eq!(parse(&render(&dock)), dock);
        assert_eq!(parse("width=5\n").prefs.width, MIN_WIDTH);
        assert_eq!(parse("width=400\n").prefs.width, MAX_WIDTH);
        assert_eq!(parse("width=47\n").prefs.width, 45, "to the step");
        assert_eq!(parse("width=wide\nedge=left\n").prefs, Prefs::default());
        // an old file with neither line gets the defaults
        assert_eq!(parse("page=A\n").prefs, Prefs::default());
    }

    #[test]
    fn a_width_at_the_edge_of_the_number_is_still_the_widest() {
        assert_eq!(Prefs::clamp_width(u32::MAX), MAX_WIDTH);
        assert_eq!(Prefs::clamp_width(u32::MAX - 1), MAX_WIDTH);
        assert_eq!(parse("width=4294967295\n").prefs.width, MAX_WIDTH);
        assert_eq!(Prefs::clamp_width(0), MIN_WIDTH);
    }

    #[test]
    fn an_app_is_moved_along_its_page() {
        let mut dock = Dock::default();
        for key in ["a", "b", "c", "d"] {
            assert!(dock.add(0, key));
        }
        let order = |dock: &Dock| dock.pages[0].apps.join("");
        assert!(dock.move_app(0, "a", 2));
        assert_eq!(
            order(&dock),
            "bcad",
            "dragged right: after the one it was dropped on"
        );
        assert!(dock.move_app(0, "d", 0));
        assert_eq!(order(&dock), "dbca", "dragged left: before it");
        assert!(dock.move_app(0, "d", 99), "past the end means the end");
        assert_eq!(order(&dock), "bcad");
        assert!(!dock.move_app(0, "d", 3), "already there");
        assert!(!dock.move_app(0, "zzz", 0), "no such app");
        assert!(!dock.move_app(5, "a", 0), "no such page");
        assert!(dock.move_app(0, "a", 0));
        assert_eq!(order(&dock), "abcd");
    }

    #[test]
    fn moving_an_app_on_one_page_leaves_the_others_alone() {
        let mut dock = Dock::default();
        dock.new_page();
        for key in ["a", "b", "c"] {
            assert!(dock.add(0, key));
            assert!(dock.add(1, key));
        }
        assert!(dock.move_app(1, "c", 0));
        assert_eq!(dock.pages[0].apps, ["a", "b", "c"]);
        assert_eq!(dock.pages[1].apps, ["c", "a", "b"]);
        assert_eq!(
            parse(&render(&dock)),
            dock,
            "and the order is what the file keeps"
        );
    }

    #[test]
    fn a_page_is_renamed_to_a_clean_free_name() {
        let mut dock = Dock::default();
        dock.new_page();
        dock.new_page();
        assert!(dock.rename_page(1, "  Music\n "));
        assert_eq!(dock.pages[1].name, "Music");
        assert!(!dock.rename_page(1, "Music"), "unchanged");
        assert!(!dock.rename_page(2, "Music"), "taken by another page");
        assert!(
            !dock.rename_page(2, "Dock"),
            "that name is the first page's"
        );
        assert!(!dock.rename_page(2, "   "), "nothing left");
        assert!(!dock.rename_page(9, "X"), "no such page");
        assert!(
            !dock.rename_page(0, "Home"),
            "the first page keeps its name"
        );
        assert!(dock.rename_page(2, &"x".repeat(50)));
        assert_eq!(dock.pages[2].name.chars().count(), MAX_NAME);
        let text = render(&dock);
        assert_eq!(parse(&text), dock, "a renamed page survives the file");
    }

    #[test]
    fn new_pages_get_free_names_and_become_current() {
        let mut dock = sample();
        let i = dock.new_page();
        assert_eq!(
            (i, dock.current, dock.pages[i].name.as_str()),
            (3, 3, "Page 4")
        );
        dock.pages[3].name = "Page 5".into();
        let j = dock.new_page();
        assert_ne!(dock.pages[j].name, "Page 5", "a taken name is skipped");
    }

    #[test]
    fn a_page_can_be_added_under_a_name_the_user_chose() {
        let mut dock = sample();
        let before = dock.pages.len();
        let i = dock.add_page("  Games\t ").expect("a free name");
        assert_eq!(
            (i, dock.current, dock.pages[i].name.as_str()),
            (before, before, "Games")
        );
        assert!(dock.pages[i].apps.is_empty());
        assert_eq!(dock.add_page("Games"), None, "a taken name");
        assert_eq!(
            dock.add_page(FIRST_PAGE),
            None,
            "the first page's name is taken"
        );
        assert_eq!(dock.add_page("  \t"), None, "nothing left of it");
        assert_eq!(dock.pages.len(), before + 1);
        assert_eq!(dock.free_page_name(), "Page 5");
    }

    #[test]
    fn deleting_a_page_keeps_the_shown_one_or_steps_back_and_the_first_stays() {
        let mut dock = sample(); // current = 2 (Music)
        assert!(dock.delete_page(1));
        assert_eq!(
            (dock.current, dock.current_page().name.as_str()),
            (1, "Music")
        );
        assert!(!dock.delete_page(0), "the Dock page cannot go");

        let mut dock = sample();
        assert!(dock.delete_page(2));
        assert_eq!(dock.current_page().name, "Software");
        assert!(!dock.delete_page(7));
    }

    #[test]
    fn the_dock_page_is_first_even_if_the_file_has_it_elsewhere_or_not_at_all() {
        let dock = parse("current=B\npage=A\npage=B\n");
        let names: Vec<&str> = dock.pages.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Dock", "A", "B"]);
        assert_eq!(dock.current_page().name, "B");
        let dock = parse("page=A\npage=Dock\napp=k\n");
        assert_eq!(dock.pages[0].name, "Dock");
        assert_eq!(dock.pages[0].apps, vec!["k"], "its apps went with it");
    }
}

/// Properties that must hold for any text and any sequence of edits, not just the examples above.
#[cfg(test)]
mod properties {
    use std::collections::HashSet;

    use proptest::prelude::*;

    use super::*;

    /// What every dock must satisfy, however it was made.
    fn assert_sound(dock: &Dock) {
        assert!(!dock.pages.is_empty(), "there is always a page");
        assert_eq!(
            dock.pages[0].name, FIRST_PAGE,
            "the first page is the Dock page"
        );
        assert!(dock.current < dock.pages.len(), "the shown page exists");
        let names: HashSet<&str> = dock.pages.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names.len(), dock.pages.len(), "page names are unique");
        assert!(
            dock.pages.iter().all(|p| !p.name.is_empty()),
            "no unnamed page"
        );
        for page in &dock.pages {
            let keys: HashSet<&str> = page.apps.iter().map(String::as_str).collect();
            assert_eq!(keys.len(), page.apps.len(), "an app is on a page once");
            assert!(page.apps.iter().all(|k| !k.is_empty()), "no empty app key");
        }
        assert!((MIN_WIDTH..=MAX_WIDTH).contains(&dock.prefs.width));
    }

    /// A line the file format knows, or does not, with arbitrary text after it.
    fn line() -> impl Strategy<Value = String> {
        (
            prop::sample::select(vec![
                "page=",
                "tab=",
                "app=",
                "current=",
                "width=",
                "edge=",
                "autohide=",
                "reserve=",
                "returnhome=",
                "monitor=",
                "hotkey=",
                "",
                "# ",
                "future=",
            ]),
            "[ -~\\t]{0,10}",
        )
            .prop_map(|(key, rest)| format!("{key}{rest}"))
    }

    fn file_text() -> impl Strategy<Value = String> {
        (prop::collection::vec(line(), 0..30), prop::bool::ANY)
            .prop_map(|(lines, crlf)| lines.join(if crlf { "\r\n" } else { "\n" }))
    }

    /// One edit a user can make.
    #[derive(Clone, Debug)]
    enum Edit {
        NewPage,
        Rename(usize, String),
        Delete(usize),
        Add(usize, String),
        Remove(usize, String),
        Move(usize, String, usize),
    }

    fn edit() -> impl Strategy<Value = Edit> {
        let key = "[a-c]{1,2}";
        prop_oneof![
            Just(Edit::NewPage),
            (0usize..6, "\\PC{0,40}").prop_map(|(p, n)| Edit::Rename(p, n)),
            (0usize..6).prop_map(Edit::Delete),
            (0usize..6, key).prop_map(|(p, k)| Edit::Add(p, k)),
            (0usize..6, key).prop_map(|(p, k)| Edit::Remove(p, k)),
            (0usize..6, key, 0usize..8).prop_map(|(p, k, to)| Edit::Move(p, k, to)),
        ]
    }

    proptest! {
        #[test]
        fn any_text_parses_to_a_sound_dock(text in "\\PC{0,300}") {
            assert_sound(&parse(&text));
        }

        #[test]
        fn any_file_like_text_parses_to_a_sound_dock(text in file_text()) {
            assert_sound(&parse(&text));
        }

        #[test]
        fn what_is_saved_is_what_comes_back(text in file_text()) {
            let dock = parse(&text);
            prop_assert_eq!(parse(&render(&dock)), dock);
        }

        #[test]
        fn edits_never_break_the_dock(edits in prop::collection::vec(edit(), 0..40)) {
            let mut dock = Dock::default();
            for edit in edits {
                match edit {
                    Edit::NewPage => {
                        let at = dock.new_page();
                        prop_assert_eq!(at, dock.current);
                    }
                    Edit::Rename(page, name) => {
                        if dock.rename_page(page, &name) {
                            let now = &dock.pages[page].name;
                            prop_assert!(now.chars().count() <= MAX_NAME);
                            prop_assert!(!now.chars().any(char::is_control));
                            prop_assert!(page != 0, "the first page is never renamed");
                        }
                    }
                    Edit::Delete(page) => {
                        let before = dock.pages.len();
                        if dock.delete_page(page) {
                            prop_assert_eq!(dock.pages.len(), before - 1);
                            prop_assert!(page != 0, "the first page is never deleted");
                        }
                    }
                    Edit::Add(page, key) => {
                        let _ = dock.add(page, &key);
                    }
                    Edit::Move(page, key, to) => {
                        let before: Option<Vec<String>> = dock.pages.get(page).map(|p| p.apps.clone());
                        if dock.move_app(page, &key, to) {
                            let mut after = dock.pages[page].apps.clone();
                            let mut was = before.unwrap();
                            after.sort();
                            was.sort();
                            prop_assert_eq!(after, was, "moving never adds or drops an app");
                        }
                    }
                    Edit::Remove(page, key) => {
                        let _ = dock.remove(page, &key);
                        if let Some(p) = dock.pages.get(page) {
                            prop_assert!(!p.apps.contains(&key));
                        }
                    }
                }
                assert_sound(&dock);
            }
            // and whatever the edits made survives the file
            prop_assert_eq!(parse(&render(&dock)), dock);
        }

        #[test]
        fn the_width_is_always_a_step_inside_its_range(
            width in prop_oneof![any::<u32>(), (u32::MAX - 8)..=u32::MAX]
        ) {
            let clamped = Prefs::clamp_width(width);
            prop_assert!((MIN_WIDTH..=MAX_WIDTH).contains(&clamped));
            prop_assert_eq!(clamped % WIDTH_STEP, 0);
            prop_assert_eq!(Prefs::clamp_width(clamped), clamped);
        }
    }
}
