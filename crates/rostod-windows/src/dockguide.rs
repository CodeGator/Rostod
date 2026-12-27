//! Help > User guide: a glass window with the contents at the left and the guide beside it, laid out like Dunbrec's
//! user guide. It is built into the program, ends with the list of keys, and is to be kept in step with the dock:
//! when what the dock does changes, change the text here. Text is laid out with the About box's `Flow`.

use std::cell::RefCell;
use std::sync::Once;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, LoadCursorW, RegisterClassW,
    SetForegroundWindow, ShowWindow, IDC_ARROW, SW_SHOW, WM_ACTIVATE, WM_DESTROY, WM_KEYDOWN,
    WM_LBUTTONUP, WM_MOUSEWHEEL, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use crate::dockabout::{ink, Action, Flow, Laid, BAR_W, DIM, WHITE};
use crate::dockmenu::glass_panel;
use crate::dockpaint::{blit_over, fill_rrect};
use crate::dockwin::present;
use crate::glass::Bgra;
use crate::monitors::WorkArea;
use crate::text::{self, Font};

/// What a paragraph starts with if it is an item of a list ("• Term: what it does")...
const ITEM: &str = "\u{2022} ";
/// ...or a subheading within a section.
const SUBHEADING: &str = "## ";
/// The title of the last section, the keys.
const KEYS: &str = "Keyboard and mouse";

struct Section {
    title: &'static str,
    /// Paragraphs; one may start with [`ITEM`] or [`SUBHEADING`].
    text: &'static [&'static str],
}

const GUIDE: &[Section] = &[
    Section {
        title: "Getting started",
        text: &[
            "Rostod is a dock for your apps. It sits on the top or bottom edge of the screen over a \
             sheet of glass that shows your wallpaper through it, and it keeps your apps one click away.",
            "There is nothing to set up. Rostod follows your Start menu, so the apps you have installed \
             are the apps it can show. The first time it runs, it puts a few standard Windows apps on the \
             dock so there is something to see. They are File Explorer, Edge, Notepad, Calculator, Paint, \
             the Snipping Tool and Settings, whichever you have. Once you have used Rostod, it never adds \
             them again.",
            "Click an app to start it. Everything else is in the three controls at the left of the dock: \
             the arrows that scroll the apps when there are more than fit, the page button, and the menu \
             button. They are described below.",
        ],
    },
    Section {
        title: "Pages",
        text: &[
            "Apps live on named pages, so you can keep a set for work, one for music and so on. The name of \
             the page being shown is written small under the icons. The first page is called Dock. It is always there, and it can be neither renamed nor deleted.",
            "\u{2022} Switch page: Click the page button and choose a page. The page being shown has a tick.",
            "\u{2022} New page: Open the menu button's menu and choose New page…, type a name and press Enter. \
             Esc adds nothing. The page starts empty and is shown at once.",
            "\u{2022} Rename page: Open the menu button's menu and choose Rename page…, type the new name \
             and press Enter. Esc keeps the old one.",
            "\u{2022} Delete this page: Open the menu button's menu and choose Delete this page. Its apps \
             are only taken off the page; they are still installed.",
        ],
    },
    Section {
        title: "Adding and removing apps",
        text: &[
            "\u{2022} Add app…: In the menu button's menu, choose Add app…, then the first letter of the app, \
             then the app. Apps already on this page have a tick. A long list goes on under More….",
            "\u{2022} Drop a file: Drag a program or a shortcut from Explorer onto the dock to add it. Apps \
             you add this way are kept.",
            "\u{2022} Remove: Right-click an app and choose Remove from this page. The app is not \
             uninstalled, and it stays on any other page that has it.",
            "The list of apps follows your Start menu. Its folders are watched, so a program you install \
             appears in Add app… within a couple of seconds, and Store apps are read again every few \
             minutes.",
        ],
    },
    Section {
        title: "Using an app's menu",
        text: &[
            "Right-click an app on the dock to open its menu.",
            "\u{2022} Move to page…: Takes the app off this page and puts it on the one you choose.",
            "\u{2022} Copy to page…: Puts it on another page as well. Both choices need a second page.",
            "\u{2022} Remove from this page: Takes it off the dock.",
            "\u{2022} Run as administrator: Starts the app with administrator rights. Windows asks you to \
             confirm. This is offered for apps that come from a shortcut, not for Store apps.",
            "\u{2022} Open file location: Opens the folder that holds the app's shortcut in Explorer. This \
             is offered for the same apps.",
        ],
    },
    Section {
        title: "Rearranging and dragging out",
        text: &[
            "\u{2022} Rearrange: Press an icon and drag it left or right along the dock. The icon dims, a bar \
             shows where it will land, and letting go drops it there. The new order is saved.",
            "\u{2022} Drag out: Pull an icon off the dock, onto the desktop or into a folder, to make a \
             shortcut to the app. The icon stays on the dock. Press Esc during the drag to cancel it.",
            "A click that does not move is still a click, so an app starts as usual.",
        ],
    },
    Section {
        title: "Summoning and hiding",
        text: &[
            "With Hide when not in use on, the dock slides away until you need it. Bring the pointer to \
             the screen edge, or summon it.",
            "\u{2022} Shortcut: Press the summon shortcut (ctrl+alt+space unless you changed it). The dock \
             comes out for 5 seconds and opens the page menu.",
            "\u{2022} Tray: Click Rostod's icon in the tray.",
            "\u{2022} Start Rostod again: Launching it a second time does the same. Only one copy runs at a time.",
            "If another program already holds the shortcut, Preferences says \"Taken: pick another\", and \
             you can choose a different one.",
        ],
    },
    Section {
        title: "Preferences",
        text: &[
            "Choose Preferences… from the menu button's menu. Changes take effect as you make them. Esc, or \
             a click anywhere else, closes the box.",
            "\u{2022} Maximum width: How wide the dock may grow, as a share of the screen.",
            "\u{2022} Top or bottom: Which edge of the screen the dock sits on.",
            "\u{2022} Hide when not in use: Slides the dock away until you summon it or bring the pointer to the edge.",
            "\u{2022} Keep windows clear: Reserves the dock's space so maximised windows stop short of it. It \
             does nothing while the dock hides itself.",
            "\u{2022} Start at sign-in: Starts Rostod when you sign in to Windows. Available to installed and \
             portable copies only.",
            "\u{2022} Display: Which monitor the dock appears on.",
            "\u{2022} Summon shortcut: The key combination that brings the dock out.",
            "\u{2022} Refresh icons: Reads every app's icon again, if one looks wrong.",
        ],
    },
    Section {
        title: "Updates",
        text: &[
            "Choose Check for updates… from the menu button's menu to see whether there is a newer version. \
             Rostod asks GitHub only when you choose it, and sends nothing about you or your computer. \
             Nothing is downloaded or installed until you say so.",
            "\u{2022} Update now: Downloads the new installer, checks it against the checksum published with the \
             release, then closes Rostod, installs it and starts Rostod again. Windows asks for an \
             administrator's permission. If you refuse, or the installation fails, you keep the version \
             you had and Rostod says what happened.",
            "\u{2022} Open the download page: Opens the release's page in your browser. A portable copy, or one \
             you built yourself, is offered this and not Update now.",
            "\u{2022} Cancel: Stops a download that is under way. Nothing is installed.",
            "\u{2022} Check again: Asks once more.",
            "Your pages and apps are not part of the installation, so an update never changes them.",
        ],
    },
    Section {
        title: "The tray",
        text: &[
            "Rostod lives in the tray for the whole session. Click its icon to summon the dock. Its menu has \
             Open Rostod, which does the same, and Quit Rostod, which closes the dock.",
        ],
    },
    Section {
        title: "Where things are kept",
        text: &[
            "\u{2022} Your pages and apps: In the file called dock, in the CodeGator\\Rostod folder under %APPDATA%. \
             Before each save a copy is kept as dock.bak in the CodeGator\\Rostod folder under %LOCALAPPDATA%; to \
             undo a bad change, copy it back over dock.",
            "\u{2022} The log: rostod.log, in the CodeGator\\Rostod folder under %LOCALAPPDATA%. It rolls through four \
             files, so it never grows without limit. Attach it when you report a problem.",
            "If Rostod cannot read your dock file, it tells you, leaves the file alone and keeps what you \
             change in a file called dock.new beside it.",
            "If a save fails, Rostod says so once. What you changed since is lost when Rostod closes, and \
             it tries again at your next change.",
        ],
    },
];

/// The keys and what they do, shown last.
const KEY_LIST: &[(&str, &str)] = &[
    (
        "ctrl+alt+space",
        "Summon the dock (the default; change it in Preferences)",
    ),
    (
        "Esc",
        "Close a menu, a box or this guide; cancel a drag off the dock",
    ),
    ("Click", "Start an app, or use the control you pointed at"),
    ("Right-click", "Open an app's menu, or the menu button's"),
    ("Drag along the dock", "Rearrange the apps"),
    (
        "Drag off the dock",
        "Make a shortcut on the desktop or in a folder",
    ),
    (
        "Mouse wheel on the dock",
        "Scroll the apps along, when there are more than fit",
    ),
    ("Mouse wheel on this guide", "Scroll the text"),
];

/// Every section's title, the keys last.
fn titles() -> impl Iterator<Item = &'static str> {
    GUIDE.iter().map(|s| s.title).chain([KEYS])
}

// Metrics in points.
const WIDTH: f32 = 780.0;
const HEIGHT: f32 = 600.0;
const PAD: f32 = 22.0;
const HEAD_Y: f32 = 16.0;
const BODY_Y: f32 = 52.0;
const LIST_W: f32 = 200.0;
const ROW_H: f32 = 28.0;

// ---------- what the guide says, laid out ----------

/// One paragraph: a subheading, an item of a list (its term on a line of its own, in bold) or plain text.
fn paragraph(f: &mut Flow, text: &str) {
    if let Some(title) = text.strip_prefix(SUBHEADING) {
        f.gap(6.0);
        f.text(title, 14.0, true, WHITE, Action::None, 0.0, false);
        f.gap(2.0);
    } else if let Some(item) = text.strip_prefix(ITEM) {
        match item.split_once(": ") {
            Some((term, rest)) => {
                f.text(
                    &format!("{ITEM}{term}"),
                    12.5,
                    true,
                    WHITE,
                    Action::None,
                    6.0,
                    false,
                );
                f.text(rest, 12.5, false, WHITE, Action::None, 22.0, false);
            }
            None => f.text(text, 12.5, false, WHITE, Action::None, 6.0, false),
        }
        f.gap(4.0);
    } else {
        f.text(text, 12.5, false, WHITE, Action::None, 0.0, false);
        f.gap(5.0);
    }
}

/// The whole guide, and where each section's heading is (px from the top).
fn text_pane(width: f32, scale: f32) -> (Laid, Vec<f32>) {
    let mut f = Flow::new(width, scale);
    let mut starts = Vec::new();
    for (i, title) in titles().enumerate() {
        starts.push(f.y);
        f.text(title, 17.0, true, WHITE, Action::None, 0.0, false);
        f.gap(4.0);
        match GUIDE.get(i) {
            Some(section) => section.text.iter().for_each(|p| paragraph(&mut f, p)),
            None => {
                for (key, what) in KEY_LIST {
                    f.text(key, 12.5, true, WHITE, Action::None, 6.0, false);
                    f.text(what, 12.5, false, DIM, Action::None, 22.0, false);
                    f.gap(4.0);
                }
            }
        }
        f.gap(18.0);
    }
    (f.finish(), starts)
}

/// The list of sections, one row each.
fn contents_pane(width: f32, scale: f32) -> Laid {
    let mut f = Flow::new(width, scale);
    let font = Font::ui((12.5 * scale).round() as i32);
    let row = ROW_H * scale;
    for (i, title) in titles().enumerate() {
        let h = text::measure("Ag", font).1 as f32;
        f.laid.bands.push((f.y, row, i));
        f.laid.runs.push(crate::dockabout::Run {
            x: 6.0 * scale,
            y: f.y + (row - h) / 2.0,
            w: width,
            h,
            text: title.to_string(),
            font,
            rgb: WHITE,
            action: Action::Pick(i),
        });
        f.y += row;
    }
    f.finish()
}

// ---------- the window ----------

/// What to show and where.
pub struct Request {
    pub scale: f32,
    pub work: WorkArea,
}

struct Box_ {
    scale: f32,
    w: i32,
    h: i32,
    origin: (i32, i32),
    glass: Bgra,
    /// How far down the text is scrolled, in px.
    scroll: f32,
    contents: Laid,
    text: Laid,
    /// Where each section's heading is in `text`.
    starts: Vec<f32>,
}

type Rect = (f32, f32, f32, f32);

thread_local! {
    static BOX: RefCell<Option<Box_>> = const { RefCell::new(None) };
}

static REGISTER: Once = Once::new();

/// The two panes of a window `w` by `h` px at `scale`: the contents, then the text.
fn panes(w: i32, h: i32, scale: f32) -> (Rect, Rect) {
    let (x, y) = (PAD * scale, BODY_Y * scale);
    let height = h as f32 - y - PAD * scale;
    let list = LIST_W * scale;
    let gap = 8.0 * scale;
    (
        (x, y, list, height),
        (
            x + list + gap,
            y,
            w as f32 - 2.0 * PAD * scale - list - gap,
            height,
        ),
    )
}

/// The width the text has inside its pane, leaving room for the scroll bar.
fn text_width(pane: Rect, scale: f32) -> f32 {
    pane.2 - (BAR_W + 20.0) * scale
}

impl Box_ {
    fn max_scroll(&self) -> f32 {
        let pane = panes(self.w, self.h, self.scale).1;
        (self.text.height + 10.0 * self.scale - pane.3).max(0.0)
    }

    /// The section being read: the last whose heading has reached the top, or the last at the very bottom.
    fn reading(&self) -> usize {
        if self.scroll >= self.max_scroll() - 1.0 && self.max_scroll() > 0.0 {
            return self.starts.len().saturating_sub(1);
        }
        let edge = self.scroll + 12.0 * self.scale;
        self.starts.iter().rposition(|&y| y <= edge).unwrap_or(0)
    }
}

/// Show the guide, centred on the work area. One at a time. Must be called on the dock's thread.
pub fn show(request: Request) {
    close();
    let scale = if request.scale > 0.1 {
        request.scale
    } else {
        1.0
    };
    // Large for reading, but never larger than the screen.
    let w = ((WIDTH * scale).ceil() as i32).min(request.work.w - 40);
    let h = ((HEIGHT * scale).ceil() as i32).min(request.work.h - 40);
    let x = request.work.x + (request.work.w - w) / 2;
    let y = request.work.y + (request.work.h - h) / 2;
    let glass = glass_panel(w, h, (x, y), scale);
    let (list, text) = panes(w, h, scale);
    let (laid, starts) = text_pane(text_width(text, scale), scale);

    // SAFETY: `GetModuleHandleW(None)` is this process's own module. `wc` and its class name outlive `RegisterClassW`,
    // and `proc` is an `extern "system"` window procedure.
    REGISTER.call_once(|| unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            lpszClassName: w!("RostodDockGuide"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
    // SAFETY: the class was registered above and the names are static. The window is made on the dock's thread, which
    // pumps its messages.
    let hwnd = unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("RostodDockGuide"),
            w!("Rostod user guide"),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(module.into()),
            None,
        )
    };
    let Ok(hwnd) = hwnd else { return };
    BOX.with(|b| {
        *b.borrow_mut() = Some(Box_ {
            scale,
            w,
            h,
            origin: (x, y),
            glass,
            scroll: 0.0,
            contents: contents_pane(list.2 - (BAR_W + 10.0) * scale, scale),
            text: laid,
            starts,
        });
    });
    repaint(hwnd);
    // SAFETY: `hwnd` was just created on this thread and is still valid; these calls take no pointers.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Whether the guide is up.
pub fn is_open() -> bool {
    BOX.with(|b| b.borrow().is_some())
}

/// Close the guide if it is up.
pub fn close() {
    if BOX.with(|b| b.borrow().is_some()) {
        // SAFETY: `FindWindowW` is given a static class name and a null title. `DestroyWindow` acts only on windows of the
        // calling thread (the dock's, where the popups live) and fails harmlessly from any other.
        unsafe {
            if let Ok(h) = FindWindowW(w!("RostodDockGuide"), windows::core::PCWSTR::null()) {
                let _ = DestroyWindow(h);
            }
        }
        BOX.with(|b| *b.borrow_mut() = None);
    }
}

/// One pane drawn on `img`: its panel, the row `mark`ed if any, the text scrolled by `scroll`, and a scroll bar if the
/// text is taller than the pane.
fn draw_pane(
    img: &mut Bgra,
    rect: Rect,
    laid: &Laid,
    scroll: f32,
    mark: Option<usize>,
    scale: f32,
) {
    let s = scale;
    let Some(mut surface) = Bgra::new(rect.2 as u32, rect.3 as u32) else {
        return;
    };
    fill_rrect(
        &mut surface,
        (0.0, 0.0, rect.2, rect.3),
        8.0 * s,
        (255, 255, 255, 0x12),
    );
    let (left, top) = (6.0 * s, 6.0 * s);
    for &(y, h, which) in &laid.bands {
        if Some(which) == mark {
            fill_rrect(
                &mut surface,
                (4.0 * s, y - scroll + top, rect.2 - 8.0 * s - BAR_W * s, h),
                6.0 * s,
                (255, 255, 255, 0x30),
            );
        }
    }
    for run in &laid.runs {
        let y = run.y - scroll + top;
        if y + run.h < 0.0 || y > rect.3 {
            continue;
        }
        ink(&mut surface, run.font, run.rgb, &run.text, run.x + left, y);
    }
    let total = laid.height + 10.0 * s;
    let max = (total - rect.3).max(0.0);
    if max > 0.0 {
        let thumb = (rect.3 * rect.3 / total).max(24.0 * s);
        let at = scroll / max * (rect.3 - thumb);
        fill_rrect(
            &mut surface,
            (rect.2 - (BAR_W + 3.0) * s, at, BAR_W * s, thumb),
            BAR_W * s / 2.0,
            (255, 255, 255, 0x60),
        );
    }
    blit_over(img, &surface, rect.0 as i32, rect.1 as i32, 1.0);
}

fn repaint(hwnd: HWND) {
    let frame = BOX.with(|b| {
        let mut b = b.borrow_mut();
        let b = b.as_mut()?;
        let s = b.scale;
        let max = b.max_scroll();
        b.scroll = b.scroll.clamp(0.0, max);
        let mut img = b.glass.clone();
        let (list, text) = panes(b.w, b.h, s);

        let font = Font::ui((12.0 * s).round() as i32).bold();
        let name = "USER GUIDE";
        let (tw, th) = text::measure(name, font);
        ink(
            &mut img,
            font,
            WHITE,
            name,
            (b.w as f32 - tw as f32) / 2.0,
            HEAD_Y * s + (30.0 * s - th as f32) / 2.0,
        );
        draw_pane(&mut img, list, &b.contents, 0.0, Some(b.reading()), s);
        draw_pane(&mut img, text, &b.text, b.scroll, None, s);
        Some((img, b.origin))
    });
    if let Some((img, at)) = frame {
        present(hwnd, &img, at);
    }
}

fn client_xy(lparam: LPARAM) -> (f32, f32) {
    (
        ((lparam.0 & 0xFFFF) as i16) as f32,
        (((lparam.0 >> 16) & 0xFFFF) as i16) as f32,
    )
}

fn inside((l, t, w, h): Rect, x: f32, y: f32) -> bool {
    x >= l && x < l + w && y >= t && y < t + h
}

/// A click at (`x`, `y`): a section in the contents takes the text to its heading. True if the window changed.
fn click(x: f32, y: f32) -> bool {
    BOX.with(|b| {
        let mut b = b.borrow_mut();
        let Some(b) = b.as_mut() else { return false };
        let (list, _) = panes(b.w, b.h, b.scale);
        if !inside(list, x, y) {
            return false;
        }
        let ly = y - list.1 - 6.0 * b.scale;
        let Some(&(_, _, i)) = b
            .contents
            .bands
            .iter()
            .find(|&&(top, h, _)| ly >= top && ly <= top + h)
        else {
            return false;
        };
        b.scroll = b.starts.get(i).copied().unwrap_or(0.0).min(b.max_scroll());
        true
    })
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_LBUTTONUP => {
            let (x, y) = client_xy(lparam);
            if click(x, y) {
                repaint(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            BOX.with(|b| {
                if let Some(b) = b.borrow_mut().as_mut() {
                    let max = b.max_scroll();
                    b.scroll = (b.scroll - notches * 54.0 * b.scale).clamp(0.0, max);
                }
            });
            repaint(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                close();
            }
            LRESULT(0)
        }
        WM_ACTIVATE if wparam.0 & 0xFFFF == 0 => {
            close();
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_section_has_text_and_a_title_of_its_own() {
        let mut all: Vec<&str> = titles().collect();
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), count);
        for section in GUIDE {
            assert!(!section.text.is_empty(), "{}", section.title);
        }
        assert!(!KEY_LIST.is_empty());
    }

    #[test]
    fn no_paragraph_has_stray_spaces() {
        for text in GUIDE.iter().flat_map(|s| s.text) {
            assert!(!text.contains("  ") && text.trim() == *text, "{text:?}");
        }
    }

    #[test]
    fn the_guide_names_what_the_dock_offers() {
        let all: String = GUIDE.iter().flat_map(|s| s.text).copied().collect();
        // every entry of the menu button's menu and of an app's menu
        for label in [
            "Add app…",
            "New page…",
            "Rename page…",
            "Delete this page",
            "Preferences…",
            "Move to page…",
            "Copy to page…",
            "Remove from this page",
            "Run as administrator",
            "Open file location",
            "Check for updates…",
            "Update now",
        ] {
            assert!(all.contains(label), "{label}");
        }
        // and every setting in Preferences
        for setting in [
            "Maximum width",
            "Top or bottom",
            "Hide when not in use",
            "Keep windows clear",
            "Start at sign-in",
            "Display",
            "Summon shortcut",
            "Refresh icons",
        ] {
            assert!(all.contains(setting), "{setting}");
        }
    }

    #[test]
    fn the_guide_lays_out_with_a_heading_for_each_section() {
        let (laid, starts) = text_pane(480.0, 1.0);
        assert_eq!(starts.len(), titles().count());
        assert!(
            starts.windows(2).all(|p| p[0] < p[1]),
            "headings come in order"
        );
        assert!(laid.height > *starts.last().unwrap());
        assert!(
            laid.runs.iter().all(|r| r.x + r.w <= 481.0),
            "no line runs past the width"
        );
        let contents = contents_pane(180.0, 1.0);
        assert_eq!(contents.bands.len(), starts.len());
    }

    #[test]
    fn the_section_being_read_follows_the_scroll() {
        let (list, text) = panes(780, 600, 1.0);
        let (laid, starts) = text_pane(text_width(text, 1.0), 1.0);
        let mut b = Box_ {
            scale: 1.0,
            w: 780,
            h: 600,
            origin: (0, 0),
            glass: Bgra::new(1, 1).unwrap(),
            scroll: 0.0,
            contents: contents_pane(list.2, 1.0),
            text: laid,
            starts: starts.clone(),
        };
        assert_eq!(b.reading(), 0);
        b.scroll = starts[2] + 1.0;
        assert_eq!(b.reading(), 2);
        b.scroll = b.max_scroll();
        assert_eq!(b.reading(), starts.len() - 1, "the end is the last section");
    }
}
