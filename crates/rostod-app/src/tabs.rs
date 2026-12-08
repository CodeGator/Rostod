//! Tab strip state and the rules that change tabs.
//!
//! The tabs themselves live in [`Settings`]; this module owns the transient
//! view state (which tab is open, the name editor, the Add apps picker, the
//! drag) and every mutation of the stored list, so drawing code only reports
//! what the user did.

use std::time::Instant;

use eframe::egui;

use rostod_core::settings::{self, Settings, Tab, TabSize};

/// Which tab is showing and what the strip has open.
pub struct TabView {
    /// The open tab, or `None` for Start.
    pub active: Option<usize>,
    /// A name being typed: the tab it renames, or `None` to create one.
    pub editor: Option<(Option<usize>, String)>,
    /// The tab whose Add apps list is open, anchored where its button was.
    pub picker: Option<(usize, egui::Pos2)>,
    pub picker_query: String,
    pub picker_opened: Instant,
    /// An app key being dragged from Start toward a tab pill.
    pub drag: Option<String>,
    /// The pill under the pointer while an app is being dragged.
    pub drag_hover: Option<usize>,
    /// The tab being dragged along the strip to change its place.
    pub moving: Option<usize>,
    /// A tile being dragged inside a tab: the tab, and the app's place in
    /// that tab's stored list.
    pub moving_app: Option<(usize, usize)>,
}

impl Default for TabView {
    fn default() -> Self {
        Self {
            active: None,
            editor: None,
            picker: None,
            picker_query: String::new(),
            picker_opened: Instant::now(),
            drag: None,
            drag_hover: None,
            moving: None,
            moving_app: None,
        }
    }
}

impl TabView {
    /// Show Start or a tab. Unknown indices are ignored.
    pub fn activate(&mut self, target: Option<usize>, tab_count: usize) {
        if let Some(index) = target {
            if index >= tab_count {
                return;
            }
        }
        self.active = target;
        self.editor = None;
        self.picker = None;
    }

    /// Ctrl+Tab through Start and the tabs; wraps at either end.
    pub fn cycle(&mut self, tab_count: usize, step: isize) {
        let total = tab_count + 1;
        let current = self.active.map(|index| index + 1).unwrap_or(0) as isize;
        let next = (current + step).rem_euclid(total as isize) as usize;
        self.activate(if next == 0 { None } else { Some(next - 1) }, tab_count);
    }

    /// Create (target `None`) or rename a tab. Returns true when the open tab
    /// changed. Names are cleaned, trimmed and kept distinct.
    pub fn set_name(&mut self, settings: &mut Settings, target: Option<usize>, raw: &str) -> bool {
        let name = settings::clean_tab_name(raw);
        self.editor = None;
        self.picker = None;
        if name.is_empty() {
            return false;
        }

        let mut candidate = name.clone();
        let mut copy = 2;
        while settings
            .tabs
            .iter()
            .enumerate()
            .any(|(index, tab)| Some(index) != target && tab.name.eq_ignore_ascii_case(&candidate))
        {
            candidate = format!("{name} {copy}");
            copy += 1;
        }

        match target {
            Some(index) => {
                if let Some(tab) = settings.tabs.get_mut(index) {
                    tab.name = candidate;
                }
            }
            None => {
                settings.tabs.push(Tab {
                    name: candidate,
                    apps: Vec::new(),
                    size: TabSize::default(),
                });
                self.active = Some(settings.tabs.len() - 1);
            }
        }
        settings::save(settings);
        self.active != target && target.is_none()
    }

    /// Remove a tab, keeping the open tab pointing at the same name.
    pub fn delete(&mut self, settings: &mut Settings, index: usize) {
        if index >= settings.tabs.len() {
            return;
        }
        settings.tabs.remove(index);
        self.picker = None;
        self.editor = None;
        self.active = match self.active {
            Some(active) if active == index => None,
            Some(active) if active > index => Some(active - 1),
            other => other,
        };
        settings::save(settings);
    }

    /// Drag one tab onto another: the moved tab takes the target's place and
    /// the open tab follows its name. Returns true when the order changed.
    pub fn move_tab(&mut self, settings: &mut Settings, from: usize, to: usize) -> bool {
        let count = settings.tabs.len();
        if from >= count || to >= count || from == to {
            return false;
        }
        let tab = settings.tabs.remove(from);
        settings.tabs.insert(to, tab);
        self.active = self.active.map(|active| {
            if active == from {
                to
            } else if from < to && active > from && active <= to {
                active - 1
            } else if from > to && active >= to && active < from {
                active + 1
            } else {
                active
            }
        });
        self.moving = None;
        settings::save(settings);
        true
    }

    /// Move one app within its tab: the stored list is the page's order, so a
    /// splice is the whole operation. Returns true when the order changed.
    pub fn move_app(
        &mut self,
        settings: &mut Settings,
        tab: usize,
        from: usize,
        to: usize,
    ) -> bool {
        let Some(page) = settings.tabs.get_mut(tab) else {
            return false;
        };
        let count = page.apps.len();
        if from >= count || to >= count || from == to {
            return false;
        }
        let key = page.apps.remove(from);
        page.apps.insert(to, key);
        self.moving_app = None;
        settings::save(settings);
        true
    }

    /// Choose how large a tab draws its tiles. Returns true when it changed.
    pub fn set_tab_size(&mut self, settings: &mut Settings, tab: usize, size: TabSize) -> bool {
        let Some(page) = settings.tabs.get_mut(tab) else {
            return false;
        };
        if page.size == size {
            return false;
        }
        page.size = size;
        settings::save(settings);
        true
    }

    /// Drop an app on a tab. Returns true when the app was not already there.
    pub fn add_app(&mut self, settings: &mut Settings, index: usize, key: &str) -> bool {
        let added = settings.tab_add_app(index, key);
        if added {
            settings::save(settings);
        }
        self.drag = None;
        added
    }

    /// Close every transient popup, as the panel does when it hides.
    pub fn clear(&mut self) {
        self.picker = None;
        self.editor = None;
        self.drag = None;
        self.drag_hover = None;
        self.moving = None;
        self.moving_app = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_with(tabs: &[(&str, &[&str])]) -> Settings {
        let mut settings = Settings::default();
        for (name, apps) in tabs {
            settings.tabs.push(Tab {
                name: name.to_string(),
                apps: apps.iter().map(|app| app.to_string()).collect(),
                size: TabSize::Medium,
            });
        }
        settings
    }

    #[test]
    fn activation_ignores_unknown_tabs_and_closes_popups() {
        let mut view = TabView {
            picker: Some((0, egui::pos2(0.0, 0.0))),
            editor: Some((None, "x".to_string())),
            ..TabView::default()
        };

        view.activate(Some(3), 2);
        assert_eq!(view.active, None);

        view.activate(Some(1), 2);
        assert_eq!(view.active, Some(1));
        assert!(view.picker.is_none());
        assert!(view.editor.is_none());
    }

    #[test]
    fn cycling_wraps_from_start_through_every_tab_and_back() {
        let mut view = TabView::default();
        let mut seen = Vec::new();
        for _ in 0..4 {
            seen.push(view.active);
            view.cycle(2, 1);
        }
        assert_eq!(seen, vec![None, Some(0), Some(1), None]);
        // Four steps on lands on tab 0; one step back is Start again.
        assert_eq!(view.active, Some(0));
        view.cycle(2, -1);
        assert_eq!(view.active, None);
    }

    #[test]
    fn deleting_the_open_tab_returns_to_start() {
        let mut settings = settings_with(&[("Dev", &[]), ("Games", &[])]);
        let mut view = TabView::default();
        view.activate(Some(0), 2);

        view.delete(&mut settings, 0);

        assert_eq!(settings.tabs.len(), 1);
        assert_eq!(view.active, None);
    }

    #[test]
    fn deleting_an_earlier_tab_keeps_the_open_one() {
        let mut settings = settings_with(&[("Dev", &[]), ("Games", &[]), ("Media", &[])]);
        let mut view = TabView::default();
        view.activate(Some(2), 3);

        view.delete(&mut settings, 1);

        assert_eq!(view.active, Some(1));
        assert_eq!(settings.tabs[1].name, "Media");
    }

    #[test]
    fn deleting_a_later_tab_leaves_the_open_one_alone() {
        let mut settings = settings_with(&[("Dev", &[]), ("Games", &[])]);
        let mut view = TabView::default();
        view.activate(Some(0), 2);

        view.delete(&mut settings, 1);

        assert_eq!(view.active, Some(0));
    }

    #[test]
    fn names_are_cleaned_and_made_unique() {
        let mut settings = settings_with(&[("Dev", &[])]);
        let mut view = TabView::default();

        view.set_name(&mut settings, None, " Dev\t");
        assert_eq!(settings.tabs[1].name, "Dev 2");
        assert_eq!(view.active, Some(1));

        // Renaming a tab to its own name is allowed.
        view.set_name(&mut settings, Some(0), "dev");
        assert_eq!(settings.tabs[0].name, "dev");
    }

    #[test]
    fn an_empty_name_creates_nothing() {
        let mut settings = settings_with(&[]);
        let mut view = TabView::default();

        view.set_name(&mut settings, None, "   ");

        assert!(settings.tabs.is_empty());
        assert_eq!(view.active, None);
    }

    #[test]
    fn dragging_a_tab_right_moves_it_and_follows_the_open_tab() {
        let mut settings = settings_with(&[("Dev", &[]), ("Games", &[]), ("Media", &[])]);
        let mut view = TabView::default();
        view.activate(Some(0), 3);

        assert!(view.move_tab(&mut settings, 0, 2));

        let names: Vec<&str> = settings.tabs.iter().map(|tab| tab.name.as_str()).collect();
        assert_eq!(names, vec!["Games", "Media", "Dev"]);
        assert_eq!(view.active, Some(2));
        assert!(view.moving.is_none());
    }

    #[test]
    fn dragging_a_tab_left_keeps_the_open_tab_on_its_name() {
        let mut settings = settings_with(&[("Dev", &[]), ("Games", &[]), ("Media", &[])]);
        let mut view = TabView::default();
        view.activate(Some(1), 3);

        assert!(view.move_tab(&mut settings, 2, 0));

        let names: Vec<&str> = settings.tabs.iter().map(|tab| tab.name.as_str()).collect();
        assert_eq!(names, vec!["Media", "Dev", "Games"]);
        assert_eq!(view.active, Some(2));
    }

    #[test]
    fn moving_a_tab_onto_itself_or_past_the_end_does_nothing() {
        let mut settings = settings_with(&[("Dev", &[]), ("Games", &[])]);
        let mut view = TabView::default();

        assert!(!view.move_tab(&mut settings, 1, 1));
        assert!(!view.move_tab(&mut settings, 0, 5));
        assert_eq!(settings.tabs.len(), 2);
    }

    #[test]
    fn moving_an_app_within_a_tab_reorders_the_page() {
        let mut settings = settings_with(&[("Dev", &["code", "git", "vim"])]);
        let mut view = TabView {
            moving_app: Some((0, 1)),
            ..TabView::default()
        };

        assert!(view.move_app(&mut settings, 0, 0, 2));

        assert_eq!(
            settings.tabs[0].apps,
            vec!["git".to_string(), "vim".to_string(), "code".to_string()]
        );
        assert!(view.moving_app.is_none());
    }

    #[test]
    fn moving_an_app_onto_itself_or_past_the_end_does_nothing() {
        let mut settings = settings_with(&[("Dev", &["code", "git"])]);
        let mut view = TabView::default();

        assert!(!view.move_app(&mut settings, 0, 1, 1));
        assert!(!view.move_app(&mut settings, 0, 0, 5));
        assert!(!view.move_app(&mut settings, 4, 0, 1));
        assert_eq!(
            settings.tabs[0].apps,
            vec!["code".to_string(), "git".to_string()]
        );
    }

    #[test]
    fn a_tab_size_changes_once_and_stays_changed() {
        let mut settings = settings_with(&[("Dev", &[])]);
        let mut view = TabView::default();

        assert!(view.set_tab_size(&mut settings, 0, TabSize::Large));
        assert_eq!(settings.tabs[0].size, TabSize::Large);
        assert!(!view.set_tab_size(&mut settings, 0, TabSize::Large));
        assert!(!view.set_tab_size(&mut settings, 9, TabSize::Small));
    }

    #[test]
    fn dropping_an_app_adds_it_once_and_clears_the_drag() {
        let mut settings = settings_with(&[("Dev", &[])]);
        let mut view = TabView {
            drag: Some("code".to_string()),
            ..TabView::default()
        };

        assert!(view.add_app(&mut settings, 0, "code"));
        assert!(view.drag.is_none());
        assert!(!view.add_app(&mut settings, 0, "code"));
        assert_eq!(settings.tabs[0].apps, vec!["code".to_string()]);
    }
}
