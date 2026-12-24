//! About Rostod: a glass dialog with four tabs (Application, Contributors, License, Open Source), laid out like
//! Dunbrec's About window. Text is wrapped and drawn here, with a scroll area where a tab needs one; names that
//! are links open in the browser. The open-source list is made by `build.rs` from the workspace's Cargo.lock, so it
//! never needs updating by hand.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Once;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, LoadCursorW, RegisterClassW,
    SetForegroundWindow, ShowWindow, IDC_ARROW, SW_SHOW, WM_ACTIVATE, WM_CHAR, WM_DESTROY,
    WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEWHEEL, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::context;
use crate::dockmenu::glass_panel;
use crate::dockpaint::{blit_over, fill_rrect, stroke_rrect};
use crate::dockwin::present;
use crate::glass::Bgra;
use crate::monitors::WorkArea;
use crate::text::{self, Font};

// The generated `Component` struct, `TEXTS` and `COMPONENTS`.
include!(concat!(env!("OUT_DIR"), "/components.rs"));

const TABS: [&str; 4] = ["APPLICATION", "CONTRIBUTORS", "LICENSE", "OPEN SOURCE"];

/// The project on GitHub: where the link leads, and what it says.
const SOURCE: (&str, &str) = (
    "https://github.com/CodeGator/Rostod",
    "github.com/CodeGator/Rostod",
);
/// Rostod's own license (the MIT License).
const MIT: &str = include_str!("../../../LICENSE");
/// The notices (and licences) of the projects Rostod includes work from.
const NOTICES: &str = include_str!("../../../THIRD-PARTY-NOTICES.md");
/// Who made Rostod: the list the Contributors tab shows.
const CONTRIBUTORS: &str = include_str!("../../../CONTRIBUTORS.md");
/// CodeGator's portrait, drawn on the Application tab.
const PORTRAIT: &[u8] = include_bytes!("../../../assets/codegator-portrait.png");

// Metrics in points.
const WIDTH: f32 = 580.0;
const HEIGHT: f32 = 580.0;
const PAD: f32 = 22.0;
const TABS_Y: f32 = 16.0;
const TABS_H: f32 = 30.0;
const BODY_Y: f32 = 58.0;
const PORTRAIT_PT: f32 = 128.0;
const LIST_W: f32 = 196.0;
const ROW_H: f32 = 26.0;
pub(crate) const BAR_W: f32 = 6.0;

pub(crate) const WHITE: (u8, u8, u8) = (244, 246, 250);
pub(crate) const DIM: (u8, u8, u8) = (170, 178, 194);
const LINK: (u8, u8, u8) = (130, 200, 255);

// ---------- what a tab says, laid out ----------

/// What a click on a piece of text does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    None,
    Link(String),
    /// Choose component number n.
    Pick(usize),
}

/// A line of text in place: top-left in px, its size, and what it is.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) text: String,
    pub(crate) font: Font,
    pub(crate) rgb: (u8, u8, u8),
    pub(crate) action: Action,
}

/// A whole tab's text in place, and how tall it comes to.
#[derive(Clone, Debug, Default)]
pub(crate) struct Laid {
    pub(crate) runs: Vec<Run>,
    /// Rows that can be chosen: top, height, which.
    pub(crate) bands: Vec<(f32, f32, usize)>,
    pub(crate) height: f32,
}

/// Text drawn already: by font, colour and words.
type InkKey = (Font, (u8, u8, u8), String);

thread_local! {
    static WIDTHS: RefCell<HashMap<(Font, String), i32>> = RefCell::new(HashMap::new());
    static INK: RefCell<HashMap<InkKey, Option<Bgra>>> =
        RefCell::new(HashMap::new());
}

/// The width of `text` in `font`, remembered: a licence repeats its words a great deal.
fn width_of(font: Font, text: &str) -> i32 {
    WIDTHS.with(|c| {
        *c.borrow_mut()
            .entry((font, text.to_string()))
            .or_insert_with(|| text::measure(text, font).0)
    })
}

/// `text` broken into lines no wider than `max`, by `width`. A line that begins with spaces keeps them on every
/// line it wraps to; a word wider than `max` is left whole on a line of its own.
fn wrap(text: &str, max: i32, mut width: impl FnMut(&str) -> i32) -> Vec<String> {
    let space = width(" ");
    let mut out = Vec::new();
    for para in text.split('\n') {
        if para.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let indent: String = para.chars().take_while(|c| *c == ' ').collect();
        let indent_w = width(&indent);
        let mut line = indent.clone();
        let mut used = indent_w;
        let mut first = true;
        for word in para.split_whitespace() {
            let w = width(word);
            if !first && used + space + w > max {
                out.push(std::mem::replace(&mut line, indent.clone()));
                used = indent_w;
                first = true;
            }
            if !first {
                line.push(' ');
                used += space;
            }
            line.push_str(word);
            used += w;
            first = false;
        }
        out.push(line);
    }
    out
}

/// A licence as paragraphs: the lines a text file wraps by hand are joined, so the dialog wraps them to its own
/// width. A blank line, a change of indentation or a bullet starts a new line.
fn reflow(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let indent = |line: &str| line.len() - line.trim_start().len();
    let bullet = |line: &str| {
        let t = line.trim_start();
        t.starts_with("- ")
            || t.starts_with("* ")
            || t.starts_with('\u{2022}')
            || t.split_once([')', '.']).is_some_and(|(n, _)| {
                !n.is_empty()
                    && n.len() < 4
                    && n.chars()
                        .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
            })
    };
    let mut out = String::new();
    let mut prev: Option<&str> = None;
    for line in text.lines() {
        match prev {
            Some(p)
                if !p.trim().is_empty()
                    && !line.trim().is_empty()
                    && indent(p) == indent(line)
                    && !bullet(line) =>
            {
                out.push(' ');
                out.push_str(line.trim_start());
            }
            Some(_) => {
                out.push('\n');
                out.push_str(line);
            }
            None => out.push_str(line),
        }
        prev = Some(line);
    }
    out
}

/// Builds a tab top to bottom.
pub(crate) struct Flow {
    /// Room for text, in px.
    width: f32,
    scale: f32,
    pub(crate) y: f32,
    pub(crate) laid: Laid,
}

impl Flow {
    pub(crate) fn new(width: f32, scale: f32) -> Flow {
        Flow {
            width,
            scale,
            y: 0.0,
            laid: Laid::default(),
        }
    }

    pub(crate) fn gap(&mut self, points: f32) {
        self.y += points * self.scale;
    }

    /// A paragraph, wrapped; `centre` puts each line in the middle of the width.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn text(
        &mut self,
        text: &str,
        points: f32,
        bold: bool,
        rgb: (u8, u8, u8),
        action: Action,
        indent: f32,
        centre: bool,
    ) {
        let mut font = Font::ui((points * self.scale).round() as i32);
        if bold {
            font = font.bold();
        }
        let indent = indent * self.scale;
        let room = (self.width - indent) as i32;
        let lh = text::measure("Ag", font).1 as f32 + 2.0 * self.scale;
        for line in wrap(text, room, |s| width_of(font, s)) {
            if !line.is_empty() {
                let w = width_of(font, &line) as f32;
                let x = if centre {
                    (self.width - w) / 2.0
                } else {
                    indent
                };
                self.laid.runs.push(Run {
                    x,
                    y: self.y,
                    w,
                    h: lh,
                    text: line,
                    font,
                    rgb,
                    action: action.clone(),
                });
            }
            self.y += lh;
        }
        self.laid.height = self.y;
    }

    pub(crate) fn finish(mut self) -> Laid {
        self.laid.height = self.laid.height.max(self.y);
        self.laid
    }
}

// ---------- the credits ----------

/// Someone credited: the name, and a link for it or for a handle beside it. What they did is in the file but is not
/// shown: a long list of names reads better without it.
#[derive(Debug, PartialEq)]
struct Credit<'a> {
    name: &'a str,
    url: Option<&'a str>,
    handle: Option<(&'a str, &'a str)>,
}

/// "[text](url)" as its text and address.
fn link(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix('[')?.strip_suffix(')')?.split_once("](")
}

/// One line of the list, as "- **Name** ([@handle](url)): role" (the name may be a link, the handle may be left
/// out). None for a line that isn't in that form.
fn credit(line: &str) -> Option<Credit<'_>> {
    let (name, rest) = line.strip_prefix("- **")?.split_once("**")?;
    let (name, url) = match link(name) {
        Some((name, url)) => (name, Some(url)),
        None => (name, None),
    };
    let (handle, role) = match rest.strip_prefix(" (") {
        Some(rest) => {
            let (handle, role) = rest.split_once("): ")?;
            (Some(link(handle)?), role)
        }
        None => (None, rest.strip_prefix(": ")?),
    };
    // the role must be there, for the line to be a credit, but it is not kept
    (!role.trim().is_empty()).then_some(Credit { name, url, handle })
}

/// The groups of the list, each with its heading and the people in it. Comments are passed over.
fn credits(text: &str) -> Vec<(&str, Vec<Credit<'_>>)> {
    let mut groups: Vec<(&str, Vec<Credit>)> = vec![];
    let mut in_comment = false;
    for line in text.lines().map(str::trim_end) {
        in_comment |= line.starts_with("<!--");
        if in_comment {
            in_comment = !line.ends_with("-->");
        } else if let Some(heading) = line.strip_prefix("## ") {
            groups.push((heading, vec![]));
        } else if let (Some(who), Some(group)) = (credit(line), groups.last_mut()) {
            group.1.push(who);
        }
    }
    groups
}

impl<'a> Credit<'a> {
    /// The handle where there is one, or else the name.
    fn shown(&self) -> &'a str {
        self.handle.map_or(self.name, |handle| handle.0)
    }
}

/// A group in the order it is shown: A to Z, whatever the case, handles without their "@".
fn alphabetical(mut people: Vec<Credit<'_>>) -> Vec<Credit<'_>> {
    people.sort_by_key(|credit| credit.shown().trim_start_matches('@').to_lowercase());
    people
}

// ---------- the tabs ----------

fn application(width: f32, scale: f32, top: f32, height: f32) -> Laid {
    let mut f = Flow::new(width, scale);
    f.y = top;
    f.text("Rostod", 40.0, true, WHITE, Action::None, 0.0, true);
    f.text(
        &format!("Version {}", env!("CARGO_PKG_VERSION")),
        13.0,
        false,
        DIM,
        Action::None,
        0.0,
        true,
    );
    f.gap(2.0);
    f.text(
        &format!("{} \u{2197}", SOURCE.1),
        13.0,
        false,
        LINK,
        Action::Link(SOURCE.0.to_string()),
        0.0,
        true,
    );
    f.gap(18.0);
    f.text(
        "A liquid-glass dock for Windows 11.",
        13.5,
        false,
        WHITE,
        Action::None,
        0.0,
        true,
    );
    f.y = f.y.max(height - 30.0 * scale);
    f.text(
        "\u{00A9} 2026 by CodeGator. Free software under the MIT License.",
        11.5,
        false,
        DIM,
        Action::None,
        0.0,
        true,
    );
    f.finish()
}

fn contributors(width: f32, scale: f32) -> Laid {
    let mut f = Flow::new(width, scale);
    f.gap(4.0);
    f.text(
        "Thank you to everyone who has helped to make Rostod.",
        12.5,
        false,
        WHITE,
        Action::None,
        0.0,
        false,
    );
    for (heading, people) in credits(CONTRIBUTORS) {
        f.gap(14.0);
        let count = if heading == "People" {
            format!("  ({})", people.len())
        } else {
            String::new()
        };
        f.text(
            &format!("{}{count}", heading.to_uppercase()),
            11.0,
            true,
            DIM,
            Action::None,
            0.0,
            false,
        );
        f.gap(3.0);
        for who in alphabetical(people) {
            let action = who
                .handle
                .map(|h| h.1)
                .or(who.url)
                .map_or(Action::None, |url| Action::Link(url.to_string()));
            let rgb = if action == Action::None { WHITE } else { LINK };
            f.text(who.shown(), 13.0, false, rgb, action, 0.0, false);
            f.gap(3.0);
        }
    }
    f.finish()
}

fn license(width: f32, scale: f32) -> Laid {
    let mut f = Flow::new(width, scale);
    f.text(&reflow(MIT), 12.0, false, WHITE, Action::None, 0.0, false);
    f.gap(18.0);
    notices(&mut f);
    f.finish()
}

/// The third-party notices, below Rostod's own licence: headings in bold, web addresses as links, and the rest
/// as paragraphs.
fn notices(f: &mut Flow) {
    fn flush(f: &mut Flow, block: &mut String) {
        if !block.trim().is_empty() {
            f.text(
                &reflow(block.trim_end()),
                12.0,
                false,
                WHITE,
                Action::None,
                0.0,
                false,
            );
            f.gap(8.0);
        }
        block.clear();
    }
    let mut block = String::new();
    for line in NOTICES.replace("\r\n", "\n").lines() {
        if line.starts_with('#') {
            flush(f, &mut block);
            let heading = line.trim_start_matches('#').trim();
            f.text(
                &heading.to_uppercase(),
                12.0,
                true,
                WHITE,
                Action::None,
                0.0,
                false,
            );
            f.gap(4.0);
        } else if line.starts_with("https://") {
            flush(f, &mut block);
            let url = line.trim();
            f.text(
                url,
                12.0,
                false,
                LINK,
                Action::Link(url.to_string()),
                0.0,
                false,
            );
            f.gap(6.0);
        } else {
            block.push_str(line);
            block.push('\n');
        }
    }
    flush(f, &mut block);
}

/// The components that match what was typed.
fn shown(filter: &str) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    (0..COMPONENTS.len())
        .filter(|&i| {
            let c = &COMPONENTS[i];
            needle.is_empty()
                || c.name.to_lowercase().contains(&needle)
                || c.license.to_lowercase().contains(&needle)
        })
        .collect()
}

fn component_list(width: f32, scale: f32, filter: &str) -> Laid {
    let mut f = Flow::new(width, scale);
    let font = Font::ui((12.0 * scale).round() as i32);
    let row = ROW_H * scale;
    let list = shown(filter);
    for &i in &list {
        let c = &COMPONENTS[i];
        let label = format!("{}  {}", c.name, c.version);
        // one line, cut with an ellipsis rather than wrapped
        let mut text = label.clone();
        while width_of(font, &text) as f32 > width && text.chars().count() > 4 {
            text.pop();
            text = text.trim_end().to_string();
            if !text.ends_with('\u{2026}') {
                text.push('\u{2026}');
            } else {
                text.pop();
                text.pop();
                text.push('\u{2026}');
            }
        }
        let h = text::measure("Ag", font).1 as f32;
        f.laid.bands.push((f.y, row, i));
        f.laid.runs.push(Run {
            x: 6.0 * scale,
            y: f.y + (row - h) / 2.0,
            w: width,
            h,
            text,
            font,
            rgb: WHITE,
            action: Action::Pick(i),
        });
        f.y += row;
    }
    if list.is_empty() {
        f.text("Nothing found.", 12.0, false, DIM, Action::None, 6.0, false);
    }
    f.finish()
}

fn component_detail(width: f32, scale: f32, sel: Option<usize>) -> Laid {
    let mut f = Flow::new(width, scale);
    let Some(c) = sel.and_then(|i| COMPONENTS.get(i)) else {
        return f.finish();
    };
    f.text(
        &format!("{}  {}", c.name, c.version),
        16.0,
        true,
        WHITE,
        Action::None,
        0.0,
        false,
    );
    if !c.link.is_empty() {
        f.text(
            &format!("{} \u{2197}", c.link),
            11.5,
            false,
            LINK,
            Action::Link(c.link.to_string()),
            0.0,
            false,
        );
    }
    if !c.description.is_empty() {
        f.gap(4.0);
        f.text(c.description, 12.0, false, WHITE, Action::None, 0.0, false);
    }
    f.gap(4.0);
    let licence = if c.license.is_empty() {
        "see below"
    } else {
        c.license
    };
    f.text(
        &format!("License: {licence}"),
        11.5,
        false,
        DIM,
        Action::None,
        0.0,
        false,
    );
    f.gap(8.0);
    let body = TEXTS.get(c.text).copied().unwrap_or_default();
    f.text(&reflow(body), 11.5, false, WHITE, Action::None, 0.0, false);
    f.finish()
}

// ---------- the window ----------

/// What to show and where.
pub struct Request {
    pub scale: f32,
    pub work: WorkArea,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    App = 0,
    Contributors = 1,
    License = 2,
    List = 3,
    Detail = 4,
}

struct Box_ {
    scale: f32,
    w: i32,
    h: i32,
    origin: (i32, i32),
    glass: Bgra,
    tab: usize,
    filter: String,
    sel: usize,
    portrait: Option<Bgra>,
    scroll: [f32; 5],
    /// Each pane's text, shared so that a paint can hold one while it draws, without copying every run.
    laid: [Option<Rc<Laid>>; 5],
}

thread_local! {
    static BOX: RefCell<Option<Box_>> = const { RefCell::new(None) };
}

static REGISTER: Once = Once::new();

impl Box_ {
    /// The inside of the window, below the tabs: left, top, width, height in px.
    fn body(&self) -> (f32, f32, f32, f32) {
        let s = self.scale;
        (
            PAD * s,
            BODY_Y * s,
            self.w as f32 - 2.0 * PAD * s,
            self.h as f32 - BODY_Y * s - PAD * s,
        )
    }

    /// The panes the shown tab has, each with its rectangle.
    fn panes(&self) -> Vec<(Pane, (f32, f32, f32, f32))> {
        let (x, y, w, h) = self.body();
        let s = self.scale;
        match self.tab {
            0 => vec![(Pane::App, (x, y, w, h))],
            1 => vec![(Pane::Contributors, (x, y, w, h))],
            2 => vec![(Pane::License, (x, y, w, h))],
            _ => {
                let top = y + 40.0 * s;
                let list_w = LIST_W * s;
                vec![
                    (Pane::List, (x, top, list_w, h - 40.0 * s)),
                    (
                        Pane::Detail,
                        (
                            x + list_w + 8.0 * s,
                            top,
                            w - list_w - 8.0 * s,
                            h - 40.0 * s,
                        ),
                    ),
                ]
            }
        }
    }

    fn tab_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let s = self.scale;
        let (x, _, w, _) = self.body();
        let each = w / TABS.len() as f32;
        (x + each * i as f32, TABS_Y * s, each, TABS_H * s)
    }

    /// The filter field of the Open Source tab.
    fn filter_rect(&self) -> (f32, f32, f32, f32) {
        let s = self.scale;
        let (x, y, w, _) = self.body();
        (x, y, w, 30.0 * s)
    }

    /// The pane's text, made when first needed.
    fn laid(&mut self, pane: Pane, rect: (f32, f32, f32, f32)) -> Rc<Laid> {
        let i = pane as usize;
        if self.laid[i].is_none() {
            let s = self.scale;
            let inner = rect.2 - (BAR_W + 14.0) * s;
            let made = match pane {
                Pane::App => application(rect.2, s, (PORTRAIT_PT + 24.0) * s, rect.3),
                Pane::Contributors => contributors(inner, s),
                Pane::License => license(inner - 12.0 * s, s),
                Pane::List => component_list(rect.2 - (BAR_W + 10.0) * s, s, &self.filter),
                Pane::Detail => {
                    let list = shown(&self.filter);
                    let sel = list.contains(&self.sel).then_some(self.sel);
                    component_detail(inner, s, sel)
                }
            };
            self.laid[i] = Some(Rc::new(made));
        }
        // Made above, so this never makes one.
        Rc::clone(self.laid[i].get_or_insert_with(Default::default))
    }

    fn max_scroll(&mut self, pane: Pane, rect: (f32, f32, f32, f32)) -> f32 {
        let h = rect.3;
        (self.laid(pane, rect).height + 10.0 * self.scale - h).max(0.0)
    }
}

/// Show the dialog, centred on the work area. One at a time. Must be called on the dock's thread.
pub fn show(request: Request) {
    close();
    let scale = if request.scale > 0.1 {
        request.scale
    } else {
        1.0
    };
    let (w, h) = (
        (WIDTH * scale).ceil() as i32,
        (HEIGHT * scale).ceil() as i32,
    );
    let x = request.work.x + (request.work.w - w) / 2;
    let y = request.work.y + (request.work.h - h) / 2;
    let glass = glass_panel(w, h, (x, y), scale);

    // SAFETY: `GetModuleHandleW(None)` is this process's own module. `wc` and its class name outlive `RegisterClassW`,
    // and `proc` is an `extern "system"` window procedure.
    REGISTER.call_once(|| unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            lpszClassName: w!("RostodDockAbout"),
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
            w!("RostodDockAbout"),
            w!("About Rostod"),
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
            tab: 0,
            filter: String::new(),
            sel: 0,
            portrait: portrait((PORTRAIT_PT * scale).round() as u32),
            scroll: [0.0; 5],
            laid: Default::default(),
        });
    });
    repaint(hwnd);
    // SAFETY: `hwnd` was just created on this thread and is still valid; these calls take no pointers.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Whether the dialog is up.
pub fn is_open() -> bool {
    BOX.with(|b| b.borrow().is_some())
}

/// Close the dialog if it is up.
pub fn close() {
    if BOX.with(|b| b.borrow().is_some()) {
        // SAFETY: `FindWindowW` is given a static class name and a null title. `DestroyWindow` acts only on windows of the
        // calling thread (the dock's, where the popups live) and fails harmlessly from any other.
        unsafe {
            if let Ok(h) = FindWindowW(w!("RostodDockAbout"), windows::core::PCWSTR::null()) {
                let _ = DestroyWindow(h);
            }
        }
        BOX.with(|b| *b.borrow_mut() = None);
    }
}

/// The portrait at `size` px square with rounded corners, premultiplied: decoded, then averaged down.
fn portrait(size: u32) -> Option<Bgra> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(PORTRAIT));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buffer).ok()?;
    let (sw, sh) = (frame.width as usize, frame.height as usize);
    let bytes = &buffer[..frame.line_size * sh];
    let channels = match frame.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return None,
    };
    let rgba = |at: usize| -> [u32; 4] {
        let p = &bytes[at * channels..at * channels + channels];
        match channels {
            1 => [p[0] as u32, p[0] as u32, p[0] as u32, 255],
            2 => [p[0] as u32, p[0] as u32, p[0] as u32, p[1] as u32],
            3 => [p[0] as u32, p[1] as u32, p[2] as u32, 255],
            _ => [p[0] as u32, p[1] as u32, p[2] as u32, p[3] as u32],
        }
    };
    let n = size as usize;
    let mut out = Bgra::new(size, size)?;
    let radius = n as f32 / 8.0;
    for y in 0..n {
        let (y0, y1) = (y * sh / n, ((y + 1) * sh / n).max(y * sh / n + 1));
        for x in 0..n {
            let (x0, x1) = (x * sw / n, ((x + 1) * sw / n).max(x * sw / n + 1));
            let mut sum = [0u32; 4];
            let mut count = 0u32;
            for yy in y0..y1.min(sh) {
                for xx in x0..x1.min(sw) {
                    let p = rgba(yy * sw + xx);
                    for k in 0..4 {
                        sum[k] += p[k];
                    }
                    count += 1;
                }
            }
            if count == 0 {
                continue;
            }
            let [r, g, b, a] = sum.map(|t| t as f32 / count as f32);
            // inside the rounded square
            let (hx, hy) = (n as f32 / 2.0, n as f32 / 2.0);
            let qx = (x as f32 + 0.5 - hx).abs() - (hx - radius);
            let qy = (y as f32 + 0.5 - hy).abs() - (hy - radius);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
            let cover = (0.5 - d).clamp(0.0, 1.0) * a / 255.0;
            let at = (y * n + x) * 4;
            out.data[at] = (b * cover) as u8;
            out.data[at + 1] = (g * cover) as u8;
            out.data[at + 2] = (r * cover) as u8;
            out.data[at + 3] = (255.0 * cover) as u8;
        }
    }
    Some(out)
}

/// `text` drawn in `font` and colour at (`x`, `y`) on `img`, remembered.
pub(crate) fn ink(img: &mut Bgra, font: Font, rgb: (u8, u8, u8), text: &str, x: f32, y: f32) {
    INK.with(|c| {
        let mut c = c.borrow_mut();
        let art = c
            .entry((font, rgb, text.to_string()))
            .or_insert_with(|| text::render(text, font, rgb));
        if let Some(art) = art {
            blit_over(img, art, x as i32 - 2, y as i32 - 2, 1.0);
        }
    });
}

fn repaint(hwnd: HWND) {
    let frame = BOX.with(|b| {
        let mut b = b.borrow_mut();
        let b = b.as_mut()?;
        let s = b.scale;
        let mut img = b.glass.clone();

        // the tabs
        for (i, name) in TABS.iter().enumerate() {
            let r = b.tab_rect(i);
            let font = Font::ui((12.0 * s).round() as i32).bold();
            let (tw, th) = text::measure(name, font);
            let on = b.tab == i;
            ink(
                &mut img,
                font,
                if on { WHITE } else { DIM },
                name,
                r.0 + (r.2 - tw as f32) / 2.0,
                r.1 + (r.3 - th as f32) / 2.0 - 2.0 * s,
            );
            if on {
                fill_rrect(
                    &mut img,
                    (r.0 + 10.0 * s, r.1 + r.3 - 3.0 * s, r.2 - 20.0 * s, 2.0 * s),
                    1.0 * s,
                    (255, 190, 90, 0xF0),
                );
            }
        }

        if b.tab == 3 {
            // the filter field
            let f = b.filter_rect();
            fill_rrect(&mut img, f, 8.0 * s, (255, 255, 255, 0x18));
            stroke_rrect(&mut img, f, 8.0 * s, 0.0, true, |_| 0x40 as f32 / 255.0);
            let font = Font::ui((13.0 * s).round() as i32);
            let (text_, rgb) = if b.filter.is_empty() {
                ("Find a component".to_string(), DIM)
            } else {
                (b.filter.clone(), WHITE)
            };
            let (_, th) = text::measure("Ag", font);
            ink(
                &mut img,
                font,
                rgb,
                &text_,
                f.0 + 10.0 * s,
                f.1 + (f.3 - th as f32) / 2.0,
            );
        }

        for (pane, rect) in b.panes() {
            let max = b.max_scroll(pane, rect);
            let i = pane as usize;
            b.scroll[i] = b.scroll[i].clamp(0.0, max);
            let scroll = b.scroll[i];
            let sel = b.sel;
            let (px, py) = (rect.2 as u32, rect.3 as u32);
            let Some(mut surface) = Bgra::new(px, py) else {
                continue;
            };
            if pane != Pane::App {
                fill_rrect(
                    &mut surface,
                    (0.0, 0.0, rect.2, rect.3),
                    8.0 * s,
                    (255, 255, 255, 0x12),
                );
            }
            let left = if pane == Pane::Contributors || pane == Pane::App {
                0.0
            } else {
                6.0 * s
            };
            let top = if pane == Pane::App { 0.0 } else { 6.0 * s };
            let portrait = (pane == Pane::App).then(|| b.portrait.clone()).flatten();
            let laid = b.laid(pane, rect);
            for &(y, h, which) in &laid.bands {
                if which == sel && y + h >= scroll && y <= scroll + rect.3 {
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
            if let Some(p) = portrait {
                blit_over(&mut surface, &p, (px as i32 - p.w as i32) / 2, 0, 1.0);
            }
            // the scroll bar
            if max > 0.0 {
                let total = laid.height + 10.0 * s;
                let thumb = (rect.3 * rect.3 / total).max(24.0 * s);
                let at = scroll / max * (rect.3 - thumb);
                fill_rrect(
                    &mut surface,
                    (rect.2 - (BAR_W + 3.0) * s, at, BAR_W * s, thumb),
                    BAR_W * s / 2.0,
                    (255, 255, 255, 0x60),
                );
            }
            blit_over(&mut img, &surface, rect.0 as i32, rect.1 as i32, 1.0);
        }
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

fn inside((l, t, w, h): (f32, f32, f32, f32), x: f32, y: f32) -> bool {
    x >= l && x < l + w && y >= t && y < t + h
}

/// A click at (`x`, `y`): a tab, a link, or a component.
fn click(x: f32, y: f32) -> bool {
    enum Hit {
        Tab(usize),
        Open(String),
        Pick(usize),
    }
    let hit = BOX.with(|b| {
        let mut b = b.borrow_mut();
        let b = b.as_mut()?;
        for i in 0..TABS.len() {
            if inside(b.tab_rect(i), x, y) {
                return Some(Hit::Tab(i));
            }
        }
        for (pane, rect) in b.panes() {
            if !inside(rect, x, y) {
                continue;
            }
            let scroll = b.scroll[pane as usize];
            let s = b.scale;
            let left = if pane == Pane::Contributors || pane == Pane::App {
                0.0
            } else {
                6.0 * s
            };
            let top = if pane == Pane::App { 0.0 } else { 6.0 * s };
            let (lx, ly) = (x - rect.0 - left, y - rect.1 + scroll - top);
            let laid = b.laid(pane, rect);
            if let Some(run) = laid
                .runs
                .iter()
                .find(|r| lx >= r.x && lx <= r.x + r.w && ly >= r.y && ly <= r.y + r.h)
            {
                match &run.action {
                    Action::Link(url) => return Some(Hit::Open(url.clone())),
                    Action::Pick(i) => return Some(Hit::Pick(*i)),
                    Action::None => {}
                }
            }
            if let Some(&(_, _, i)) = laid
                .bands
                .iter()
                .find(|&&(band, h, _)| ly >= band && ly <= band + h)
            {
                return Some(Hit::Pick(i));
            }
        }
        None
    });
    match hit {
        Some(Hit::Tab(i)) => {
            BOX.with(|b| {
                if let Some(b) = b.borrow_mut().as_mut() {
                    b.tab = i;
                }
            });
            true
        }
        Some(Hit::Open(url)) => {
            if let Err(why) = context::open_url(&url) {
                crate::log::note("opening a link", &why);
            }
            false
        }
        Some(Hit::Pick(i)) => {
            BOX.with(|b| {
                if let Some(b) = b.borrow_mut().as_mut() {
                    b.sel = i;
                    b.laid[Pane::Detail as usize] = None;
                    b.scroll[Pane::Detail as usize] = 0.0;
                }
            });
            true
        }
        None => false,
    }
}

/// A key typed into the filter field.
fn typed(c: char) -> bool {
    BOX.with(|b| {
        let mut b = b.borrow_mut();
        let Some(b) = b.as_mut() else { return false };
        if b.tab != 3 {
            return false;
        }
        match c {
            '\u{8}' => {
                if b.filter.pop().is_none() {
                    return false;
                }
            }
            c if !c.is_control() && b.filter.chars().count() < 40 => b.filter.push(c),
            _ => return false,
        }
        // the list, and the choice if it fell out of it
        b.laid[Pane::List as usize] = None;
        b.laid[Pane::Detail as usize] = None;
        b.scroll[Pane::List as usize] = 0.0;
        b.scroll[Pane::Detail as usize] = 0.0;
        let list = shown(&b.filter);
        if !list.contains(&b.sel) {
            if let Some(&first) = list.first() {
                b.sel = first;
            }
        }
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
            let at = BOX.with(|b| {
                let b = b.borrow();
                let b = b.as_ref()?;
                let mut p = windows::Win32::Foundation::POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p);
                Some((p.x as f32, p.y as f32, b.scale))
            });
            if let Some((x, y, s)) = at {
                BOX.with(|b| {
                    let mut b = b.borrow_mut();
                    let Some(b) = b.as_mut() else { return };
                    for (pane, rect) in b.panes() {
                        if inside(rect, x, y) {
                            let max = b.max_scroll(pane, rect);
                            let i = pane as usize;
                            b.scroll[i] = (b.scroll[i] - notches * 54.0 * s).clamp(0.0, max);
                        }
                    }
                });
                repaint(hwnd);
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wparam.0 as u32) {
                if typed(c) {
                    repaint(hwnd);
                }
            }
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

    /// Eight pixels a letter, whatever the letter.
    fn mono(s: &str) -> i32 {
        s.chars().count() as i32 * 8
    }

    #[test]
    fn text_wraps_at_the_width_and_keeps_blank_lines_and_indents() {
        let lines = wrap("aaa bbb ccc ddd", 8 * 7, mono);
        assert_eq!(lines, vec!["aaa bbb", "ccc ddd"]);
        assert_eq!(wrap("one\n\ntwo", 800, mono), vec!["one", "", "two"]);
        let lines = wrap("  aaa bbb ccc", 8 * 9, mono);
        assert_eq!(
            lines,
            vec!["  aaa bbb", "  ccc"],
            "the indent follows the wrap"
        );
        let lines = wrap("short enormousword x", 8 * 6, mono);
        assert_eq!(
            lines,
            vec!["short", "enormousword", "x"],
            "a long word stays whole"
        );
    }

    #[test]
    fn a_licence_is_reflowed_into_paragraphs() {
        let text = "MIT License\n\nPermission is hereby\ngranted, free of charge,\nto any person\n\n  - one\n  - two\n";
        assert_eq!(
            reflow(text),
            "MIT License\n\nPermission is hereby granted, free of charge, to any person\n\n  - one\n  - two"
        );
    }

    #[test]
    fn the_licence_tab_carries_the_notice_macdock_s_licence_requires() {
        // the MIT terms: the copyright and permission notice go with the work that came from it
        assert!(NOTICES.contains("Copyright (c) 2026 Jayson Christopher Lim"));
        assert!(NOTICES.contains("Permission is hereby granted, free of charge"));
        assert!(NOTICES.contains("copies or substantial portions of the Software."));

        let laid = license(600.0, 1.0);
        let shown: String = laid
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            shown.contains("Jayson Christopher Lim"),
            "the notice is on the tab"
        );
        assert!(
            shown.contains("MacDock".to_uppercase().as_str()),
            "under its heading"
        );
        assert!(
            laid.runs.iter().any(|r| matches!(
                &r.action,
                Action::Link(url) if url == "https://github.com/GodrezJr2/MacDock"
            )),
            "and its address is a link"
        );
        assert!(
            shown.contains("Copyright (c) 2026 CodeGator"),
            "above Rostod's own licence"
        );
    }

    #[test]
    fn the_credits_in_the_file_are_read_and_sorted() {
        let groups = credits(CONTRIBUTORS);
        assert!(!groups.is_empty());
        assert!(groups.iter().any(|(h, p)| *h == "People" && !p.is_empty()));
        let line = "- **Ann** ([@ann](https://a.example)): Bug reports: many";
        let who = credit(line).expect("a credit");
        assert_eq!(who.shown(), "@ann");
        assert_eq!(who.handle, Some(("@ann", "https://a.example")));
        assert_eq!(
            credit("- **[Ann](https://a.example)**: Testing").map(|c| c.url),
            Some(Some("https://a.example"))
        );
        assert!(credit("not a credit").is_none());
        let sorted = alphabetical(vec![
            credit("- **bob**: b").unwrap(),
            credit("- **Amy**: a").unwrap(),
        ]);
        assert_eq!(sorted[0].name, "Amy");
    }

    #[test]
    fn the_component_list_is_there_and_can_be_searched() {
        assert!(COMPONENTS.len() > 10);
        assert!(!shown("").is_empty());
        assert!(shown("zzzz-no-such-crate").is_empty());
        let one = &COMPONENTS[shown("serde")[0]];
        assert!(one.name.contains("serde"));
    }

    #[test]
    fn the_tabs_lay_out_inside_their_panes() {
        let l = license(480.0, 1.0);
        assert!(l.height > 100.0);
        let c = contributors(480.0, 1.0);
        // every person in the file is on the tab, as the name alone: nothing of what they did
        let shown: Vec<&str> = c.runs.iter().map(|r| r.text.as_str()).collect();
        let people: Vec<Credit> = credits(CONTRIBUTORS)
            .into_iter()
            .flat_map(|g| g.1)
            .collect();
        assert!(!people.is_empty());
        for who in &people {
            assert!(shown.contains(&who.shown()), "{}", who.name);
        }
        let heading = |r: &&str| r.chars().any(|c| c.is_alphabetic()) && *r == r.to_uppercase();
        assert_eq!(
            shown.iter().filter(|r| !heading(r)).count(),
            people.len() + 1,
            "the thank-you line and one line a person, and no roles"
        );
        assert!(
            c.runs.iter().all(|r| r.x + r.w <= 481.0),
            "no line runs past the width"
        );
        let app = application(520.0, 1.0, 152.0, 460.0);
        assert!(app
            .runs
            .iter()
            .any(|r| matches!(&r.action, Action::Link(u) if u == SOURCE.0)));
        let list = component_list(180.0, 1.0, "");
        assert_eq!(list.bands.len(), COMPONENTS.len());
        let detail = component_detail(300.0, 1.0, Some(0));
        assert!(detail.height > 50.0);
    }
}
