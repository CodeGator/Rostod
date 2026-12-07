//! Layout of the visible apps: rows, headings and keyboard order. Drawing and
//! navigation both read a [`Plan`], so arrows always match the screen.

use std::collections::{BTreeMap, HashSet};

use crate::apps::{AppEntry, Category};
use crate::settings::ViewMode;

pub const GAP: f32 = 8.0;
pub const INDENT: f32 = 18.0;
pub const GRID_COLS: usize = 3;
pub const GRID_H: f32 = 50.0;
pub const LIST_H: f32 = 44.0;
/// All apps' Grid view: Start's columns of tiles, under a letter.
pub const GRID_TILE_COLS: usize = 7;
pub const GRID_TILE_H: f32 = 92.0;
/// Pinned tiles, like the Start menu's grid.
pub const PIN_COLS: usize = 8;
pub const PIN_H: f32 = 104.0;
pub const PIN_GAP: f32 = 4.0;
/// Category cards per row, each a 2x2 preview with the name below.
pub const CARD_COLS: usize = 4;
pub const CARD_H: f32 = 150.0;

/// Accent swatches offered on the Themes page.
/// Breathing room between the fixed Pinned block and the scrolling list.
pub const PIN_GUTTER: f32 = 18.0;
/// Pins shown before "Show more": one row, so the All view underneath keeps
/// most of the panel rather than opening below a block of tiles.
pub const PIN_ROWS: usize = 1;
/// The Start menu only keeps a category when it holds at least this many apps;
/// the rest fall into "Other".
pub const MIN_GROUP: usize = 3;

/// One line of the current view.
pub enum Item {
    App(usize),
    Folder {
        name: String,
        count: usize,
        expanded: bool,
    },
    /// A pinned folder in the fixed Pinned grid; its apps open in a flyout.
    PinFolder {
        name: String,
        apps: Vec<usize>,
    },
    /// A category card in the Category view: a 2x2 preview and a name.
    Category {
        name: String,
        apps: Vec<usize>,
    },
}

/// A resolved pinned entry: an app, or a folder of apps, in grid order.
pub enum PinCell {
    App(usize),
    Folder { name: String, apps: Vec<usize> },
}

/// What a pin dragged across the pinned grid is currently over.
pub enum DropTarget {
    Pin(String),
    Folder(String),
}

/// A heading above a group of rows.
pub enum Header {
    /// Single initial letter, used by the alphabetical list view.
    Letter(String),
    /// The pinned grid's heading, which carries the Show more/less toggle.
    Pinned { expanded: bool },
}

impl Header {
    #[cfg(test)]
    fn text(&self) -> &str {
        match self {
            Header::Letter(text) => text,
            Header::Pinned { .. } => "Pinned",
        }
    }
}

/// One visual line. Pinned rows and app rows have different geometry, so each
/// row carries its own column count and height.
pub struct Row {
    pub header: Option<Header>,
    pub items: Vec<Item>,
    pub cols: usize,
    pub height: f32,
    /// Tiles stacked icon over name, as in Start's All apps grid.
    pub vertical: bool,
    /// Contents of an expanded Start Menu folder are inset.
    pub indented: bool,
}

/// Layout of the visible apps for the current view. Both drawing and keyboard
/// navigation read this, so arrows always match what is on screen.
pub struct Plan {
    pub rows: Vec<Row>,
    pub pinned_total: usize,
    /// Leading rows that form the fixed Pinned block (header plus grid rows).
    pub pinned_rows: usize,
}

impl Plan {
    /// A plan with no rows, used while a tab page is showing.
    pub fn empty() -> Self {
        Self {
            rows: Vec::new(),
            pinned_total: 0,
            pinned_rows: 0,
        }
    }

    pub fn build(
        results: &[usize],
        apps: &[AppEntry],
        mode: ViewMode,
        pinned: &[PinCell],
        pins_expanded: bool,
        expanded_folders: &HashSet<String>,
        query_active: bool,
    ) -> Self {
        let mut rows = Vec::new();
        let mut pinned_rows = 0usize;

        // The pinned grid sits above All and is hidden while searching, as in
        // the Start menu.
        if !query_active && !pinned.is_empty() {
            rows.push(Row {
                header: Some(Header::Pinned {
                    expanded: pins_expanded,
                }),
                items: Vec::new(),
                cols: PIN_COLS,
                height: PIN_H,
                vertical: true,
                indented: false,
            });
            let visible = if pins_expanded {
                pinned.len()
            } else {
                (PIN_COLS * PIN_ROWS).min(pinned.len())
            };
            for chunk in pinned[..visible].chunks(PIN_COLS) {
                rows.push(grid_row(
                    chunk
                        .iter()
                        .map(|cell| match cell {
                            PinCell::App(index) => Item::App(*index),
                            PinCell::Folder { name, apps } => Item::PinFolder {
                                name: name.clone(),
                                apps: apps.clone(),
                            },
                        })
                        .collect(),
                    PIN_COLS,
                    PIN_H,
                ));
            }
            // Everything from here down scrolls under the fixed pinned block.
            pinned_rows = rows.len();
        }

        // Search results always read as one plain grid, whatever view is
        // selected; only "All" has category/letter structure.
        if query_active {
            for chunk in results.chunks(GRID_COLS) {
                rows.push(grid_row(
                    chunk.iter().map(|&index| Item::App(index)).collect(),
                    GRID_COLS,
                    GRID_H,
                ));
            }
            return Self {
                rows,
                pinned_total: 0,
                pinned_rows: 0,
            };
        }

        match mode {
            ViewMode::NameList => {
                // Like the Start menu's All apps list: alphabetical with a
                // header for each initial letter, Start Menu folders kept as
                // expandable groups.
                let mut folders: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
                for &index in results {
                    if let Some(folder) = apps[index].folder.as_deref() {
                        folders.entry(folder).or_default().push(index);
                    }
                }
                // A folder holding a single app is pointless.
                folders.retain(|_, members| members.len() >= 2);

                let mut folded: HashSet<usize> = HashSet::new();
                let mut entries: Vec<(String, Item)> = Vec::with_capacity(results.len());
                for (name, members) in &folders {
                    folded.extend(members.iter().copied());
                    entries.push((
                        name.to_string(),
                        Item::Folder {
                            name: name.to_string(),
                            count: members.len(),
                            expanded: expanded_folders.contains(*name),
                        },
                    ));
                }
                for &index in results {
                    if !folded.contains(&index) {
                        entries.push((apps[index].name.clone(), Item::App(index)));
                    }
                }
                entries.sort_by_cached_key(|(name, _)| name.to_lowercase());

                let mut current: Option<char> = None;
                for (name, item) in entries {
                    let letter = initial(&name);
                    if current != Some(letter) {
                        current = Some(letter);
                        rows.push(Row {
                            header: Some(Header::Letter(letter.to_string())),
                            items: Vec::new(),
                            cols: 1,
                            height: LIST_H,
                            vertical: false,
                            indented: false,
                        });
                    }
                    let children = match &item {
                        Item::Folder {
                            name,
                            expanded: true,
                            ..
                        } => folders.get(name.as_str()).cloned().unwrap_or_default(),
                        _ => Vec::new(),
                    };
                    rows.push(list_row(item));
                    // Folder contents stay under their folder instead of being
                    // sorted into the main list, like the Start menu.
                    for child in children {
                        rows.push(indented_row(Item::App(child)));
                    }
                }
            }
            ViewMode::NameGrid => {
                // Start's All apps grid: an initial, then a row of tiles under it.
                let mut current: Option<char> = None;
                let mut row: Vec<Item> = Vec::new();
                for &index in results {
                    let letter = initial(&apps[index].name);
                    if current != Some(letter) {
                        if !row.is_empty() {
                            rows.push(tile_row(std::mem::take(&mut row)));
                        }
                        current = Some(letter);
                        rows.push(Row {
                            header: Some(Header::Letter(letter.to_string())),
                            items: Vec::new(),
                            cols: GRID_TILE_COLS,
                            height: GRID_TILE_H,
                            vertical: true,
                            indented: false,
                        });
                    }
                    row.push(Item::App(index));
                    if row.len() == GRID_TILE_COLS {
                        rows.push(tile_row(std::mem::take(&mut row)));
                    }
                }
                if !row.is_empty() {
                    rows.push(tile_row(row));
                }
            }
            ViewMode::Category => {
                let mut buckets: BTreeMap<Category, Vec<usize>> = BTreeMap::new();
                for &index in results {
                    buckets
                        .entry(apps[index].category())
                        .or_default()
                        .push(index);
                }

                let mut groups: Vec<(Category, Vec<usize>)> = Vec::new();
                let mut other: Vec<usize> = Vec::new();
                for (category, members) in buckets {
                    if category == Category::Other || members.len() < MIN_GROUP {
                        other.extend(members);
                    } else {
                        groups.push((category, members));
                    }
                }
                if !other.is_empty() {
                    groups.push((Category::Other, other));
                }

                for chunk in groups.chunks(CARD_COLS) {
                    rows.push(grid_row(
                        chunk
                            .iter()
                            .map(|(category, members)| Item::Category {
                                name: category.label().to_string(),
                                apps: members.iter().take(4).copied().collect(),
                            })
                            .collect(),
                        CARD_COLS,
                        CARD_H,
                    ));
                }
            }
        }

        Self {
            rows,
            pinned_total: pinned.len(),
            pinned_rows,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len(&self) -> usize {
        self.rows.iter().map(|row| row.items.len()).sum()
    }

    pub fn item_at(&self, position: usize) -> Option<&Item> {
        let mut seen = 0;
        for row in &self.rows {
            if position < seen + row.items.len() {
                return row.items.get(position - seen);
            }
            seen += row.items.len();
        }
        None
    }

    /// Move a whole row up or down, keeping the column when that row is long
    /// enough.
    pub fn vertical(&self, position: usize, direction: isize) -> usize {
        let Some((row, column)) = self.locate(position) else {
            return position;
        };
        let mut candidate = row as isize + direction;
        while candidate >= 0 && (candidate as usize) < self.rows.len() {
            let index = candidate as usize;
            if !self.rows[index].items.is_empty() {
                return self.position_in(index, column);
            }
            candidate += direction;
        }
        position
    }

    pub fn locate(&self, position: usize) -> Option<(usize, usize)> {
        let mut seen = 0;
        for (index, row) in self.rows.iter().enumerate() {
            if row.items.is_empty() {
                continue;
            }
            if position < seen + row.items.len() {
                return Some((index, position - seen));
            }
            seen += row.items.len();
        }
        None
    }

    pub fn position_in(&self, row_index: usize, column: usize) -> usize {
        let mut seen = 0;
        for (index, row) in self.rows.iter().enumerate() {
            if row.items.is_empty() {
                continue;
            }
            if index == row_index {
                return seen + column.min(row.items.len() - 1);
            }
            seen += row.items.len();
        }
        0
    }
}

fn grid_row(items: Vec<Item>, cols: usize, height: f32) -> Row {
    Row {
        header: None,
        items,
        cols,
        height,
        vertical: false,
        indented: false,
    }
}

fn list_row(item: Item) -> Row {
    grid_row(vec![item], 1, LIST_H)
}

/// One row of Start's All apps grid.
fn tile_row(items: Vec<Item>) -> Row {
    Row {
        header: None,
        items,
        cols: GRID_TILE_COLS,
        height: GRID_TILE_H,
        vertical: true,
        indented: false,
    }
}
fn indented_row(item: Item) -> Row {
    Row {
        indented: true,
        ..list_row(item)
    }
}

fn initial(name: &str) -> char {
    name.chars()
        .next()
        .map(|first| {
            if first.is_alphabetic() {
                first.to_ascii_uppercase()
            } else {
                '#'
            }
        })
        .unwrap_or('#')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::Target;

    fn app_at(plan: &Plan, position: usize) -> usize {
        match plan.item_at(position) {
            Some(Item::App(index)) => *index,
            _ => panic!("expected an app at {position}"),
        }
    }

    fn app(name: &str) -> AppEntry {
        AppEntry {
            name: name.to_string(),
            name_lower: name.to_lowercase(),
            key: name.to_string(),
            folder: None,
            target: Target::Aumid(name.to_string()),
        }
    }

    fn in_folder(name: &str, folder: &str) -> AppEntry {
        AppEntry {
            folder: Some(folder.to_string()),
            ..app(name)
        }
    }

    fn headers(plan: &Plan) -> Vec<String> {
        plan.rows
            .iter()
            .filter_map(|row| row.header.as_ref().map(|header| header.text().to_string()))
            .collect()
    }

    fn build(apps: &[AppEntry], mode: ViewMode) -> Plan {
        let results: Vec<usize> = (0..apps.len()).collect();
        Plan::build(&results, apps, mode, &[], false, &HashSet::new(), false)
    }

    fn names(plan: &Plan, apps: &[AppEntry]) -> Vec<String> {
        (0..plan.len())
            .filter_map(|position| match plan.item_at(position) {
                Some(Item::App(index)) => Some(apps[*index].name.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn list_mode_puts_a_header_before_each_letter() {
        let apps = vec![
            app("Zebra"),
            app("apple"),
            app("7-Zip"),
            app("Banana"),
            app("Adua"),
        ];
        let plan = build(&apps, ViewMode::NameList);

        assert_eq!(headers(&plan), vec!["#", "A", "B", "Z"]);
        assert_eq!(
            names(&plan, &apps),
            vec!["7-Zip", "Adua", "apple", "Banana", "Zebra"]
        );
    }

    #[test]
    fn grid_mode_puts_a_letter_above_each_row_of_tiles() {
        let apps = vec![
            app("Alpha"),
            app("Anvil"),
            app("Archer"),
            app("Atlas"),
            app("Audio"),
            app("Azure"),
            app("Axe"),
            app("Beta"),
        ];
        let plan = build(&apps, ViewMode::NameGrid);

        assert_eq!(headers(&plan), vec!["A", "B"]);
        // Seven tiles per row, so the eighth app starts the next one.
        let widths: Vec<usize> = plan.rows.iter().map(|row| row.items.len()).collect();
        assert_eq!(widths, vec![0, 7, 0, 1]);
        assert!(plan.rows[1].vertical);
    }

    #[test]
    fn list_mode_navigation_skips_headers() {
        let apps = vec![app("Alpha"), app("Beta"), app("Bravo"), app("Charlie")];
        let plan = build(&apps, ViewMode::NameList);

        // Down from Alpha lands on Beta, not on the "B" header row.
        let next = plan.vertical(0, 1);
        assert_eq!(apps[app_at(&plan, next)].name, "Beta");
        let third = plan.vertical(next, 1);
        assert_eq!(apps[app_at(&plan, third)].name, "Bravo");
    }

    #[test]
    fn category_groups_need_three_apps_and_the_rest_go_to_other() {
        let apps = vec![
            app("Visual Studio Code"),
            app("Android Studio"),
            app("Docker Desktop"),
            app("VLC media player"),
        ];
        let plan = build(&apps, ViewMode::Category);

        // Media has a single app, so it is folded into Other. Each group is a
        // card whose 2x2 preview holds up to four apps.
        let cards: Vec<(&str, usize)> = (0..plan.len())
            .filter_map(|position| match plan.item_at(position) {
                Some(Item::Category { name, apps }) => Some((name.as_str(), apps.len())),
                _ => None,
            })
            .collect();
        assert_eq!(cards, vec![("Developer", 3), ("Other", 1)]);
    }

    #[test]
    fn pinned_rows_are_separate_from_the_scrolling_list() {
        let apps = vec![app("Alpha"), app("Beta"), app("Gamma"), app("Delta")];
        let results: Vec<usize> = (0..apps.len()).collect();
        let pinned = vec![PinCell::App(2), PinCell::App(0)];
        let plan = Plan::build(
            &results,
            &apps,
            ViewMode::NameGrid,
            &pinned,
            false,
            &HashSet::new(),
            false,
        );

        // Pinned header + one grid row are fixed; the rest scrolls.
        assert_eq!(plan.pinned_rows, 2);
        assert_eq!(plan.len(), 6);
    }

    #[test]
    fn pins_collapse_to_one_row_until_they_are_expanded() {
        let apps: Vec<AppEntry> = (0..12)
            .map(|index| app(&format!("App {index:02}")))
            .collect();
        let results: Vec<usize> = (0..apps.len()).collect();
        let pinned: Vec<PinCell> = (0..apps.len()).map(PinCell::App).collect();

        let collapsed = Plan::build(
            &results,
            &apps,
            ViewMode::NameGrid,
            &pinned,
            false,
            &HashSet::new(),
            false,
        );

        // Header plus one row of eight; the other four wait behind "Show more"
        // so the All view keeps the rest of the panel.
        assert_eq!(collapsed.pinned_rows, 2);
        assert_eq!(collapsed.rows[1].items.len(), PIN_COLS);

        let expanded = Plan::build(
            &results,
            &apps,
            ViewMode::NameGrid,
            &pinned,
            true,
            &HashSet::new(),
            false,
        );
        assert_eq!(expanded.pinned_rows, 3);
    }

    #[test]
    fn a_pinned_folder_takes_one_grid_slot() {
        let apps = vec![app("Alpha"), app("Beta"), app("Gamma")];
        let results: Vec<usize> = (0..apps.len()).collect();
        let pinned = vec![
            PinCell::App(0),
            PinCell::Folder {
                name: "Folder".to_string(),
                apps: vec![1, 2],
            },
        ];
        let plan = Plan::build(
            &results,
            &apps,
            ViewMode::NameGrid,
            &pinned,
            false,
            &HashSet::new(),
            false,
        );

        // Header + one row; the two apps inside the folder do not each take a
        // slot of their own.
        assert_eq!(plan.pinned_rows, 2);
        assert!(matches!(plan.item_at(1), Some(Item::PinFolder { .. })));
        assert_eq!(plan.len(), 5);
    }

    #[test]
    fn list_mode_keeps_folders_with_several_apps() {
        let apps = vec![
            app("Alpha"),
            in_folder("Windows Tools A", "Windows Tools"),
            in_folder("Windows Tools B", "Windows Tools"),
        ];
        let plan = build(&apps, ViewMode::NameList);

        assert_eq!(headers(&plan), vec!["A", "W"]);
        assert!(matches!(plan.item_at(0), Some(Item::App(_))));
        match plan.item_at(1) {
            Some(Item::Folder {
                name,
                count,
                expanded,
            }) => {
                assert_eq!(name, "Windows Tools");
                assert_eq!(*count, 2);
                assert!(!expanded);
            }
            _ => panic!("expected a folder row"),
        }
        // Collapsed folders hide their apps.
        assert_eq!(names(&plan, &apps), vec!["Alpha"]);
    }
}
