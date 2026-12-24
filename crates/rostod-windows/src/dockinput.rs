//! A glass popup with one line of text to edit, for the dock: the same liquid glass as the menus, a title, a field
//! with a caret, Enter to accept and Esc to cancel. It is a layered window on the dock's thread, and it closes
//! (cancelling) when anything else is activated.

use std::cell::RefCell;
use std::sync::Once;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_BACK, VK_CONTROL, VK_DELETE, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT,
    VK_RETURN, VK_RIGHT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, KillTimer, LoadCursorW,
    RegisterClassW, SetForegroundWindow, SetTimer, ShowWindow, IDC_IBEAM, SW_SHOW, WM_ACTIVATE,
    WM_CHAR, WM_DESTROY, WM_KEYDOWN, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::dockmenu::{glass_panel, place_near, Anchor};
use crate::dockpaint::{blit_over, fill_rrect, stroke_rrect};
use crate::dockwin::present;
use crate::glass::Bgra;
use crate::monitors::WorkArea;
use crate::text::{self, Font};

// Metrics in points.
const WIDTH: f32 = 320.0;
const HEIGHT: f32 = 108.0;
const PAD: f32 = 18.0;
const TITLE_Y: f32 = 14.0;
const FIELD_Y: f32 = 48.0;
const FIELD_H: f32 = 42.0;
const FIELD_PAD: f32 = 12.0;
const TEXT_PX: f32 = 15.0;
const TITLE_PX: f32 = 13.0;
const BLINK_MS: u32 = 530;
const BLINK_TIMER: usize = 1;

/// The line being edited, apart from any window so it can be tested: the characters, the caret between two of
/// them, and whether the whole line is still selected (as it is when the box opens, so typing replaces it).
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub chars: Vec<char>,
    pub caret: usize,
    pub selected: bool,
    pub max: usize,
}

impl Edit {
    pub fn new(text: &str, max: usize) -> Edit {
        let chars: Vec<char> = text.chars().take(max).collect();
        Edit {
            caret: chars.len(),
            selected: !chars.is_empty(),
            chars,
            max,
        }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    /// Typed text replaces the selection, or goes in at the caret. Control characters are ignored.
    pub fn insert(&mut self, c: char) {
        if c.is_control() {
            return;
        }
        if self.selected {
            self.chars.clear();
            self.caret = 0;
            self.selected = false;
        }
        if self.chars.len() < self.max {
            self.chars.insert(self.caret, c);
            self.caret += 1;
        }
    }

    pub fn backspace(&mut self) {
        if self.selected {
            self.chars.clear();
            self.caret = 0;
            self.selected = false;
        } else if self.caret > 0 {
            self.caret -= 1;
            self.chars.remove(self.caret);
        }
    }

    pub fn delete(&mut self) {
        if self.selected {
            self.backspace();
        } else if self.caret < self.chars.len() {
            self.chars.remove(self.caret);
        }
    }

    pub fn left(&mut self) {
        if self.selected {
            self.caret = 0;
            self.selected = false;
        } else {
            self.caret = self.caret.saturating_sub(1);
        }
    }

    pub fn right(&mut self) {
        if self.selected {
            self.caret = self.chars.len();
            self.selected = false;
        } else {
            self.caret = (self.caret + 1).min(self.chars.len());
        }
    }

    pub fn home(&mut self) {
        self.caret = 0;
        self.selected = false;
    }

    pub fn end(&mut self) {
        self.caret = self.chars.len();
        self.selected = false;
    }

    pub fn select_all(&mut self) {
        self.selected = !self.chars.is_empty();
        self.caret = self.chars.len();
    }
}

/// What to ask and where.
pub struct Request {
    pub title: String,
    pub initial: String,
    pub max: usize,
    pub scale: f32,
    /// The screen point the box rises from, as for a menu.
    pub anchor: Anchor,
    pub work: WorkArea,
    /// Called with the text when Enter is pressed, once the box has closed.
    pub on_done: Box<dyn FnOnce(String)>,
}

struct Input {
    edit: Edit,
    scale: f32,
    glass: Bgra,
    title: Option<Bgra>,
    origin: (i32, i32),
    caret_on: bool,
    /// The first half of a character beyond the Basic Multilingual Plane, which `WM_CHAR` delivers in two.
    high: Option<u16>,
    on_done: Option<Box<dyn FnOnce(String)>>,
}

/// The character a `WM_CHAR` code unit completes, if it does. Windows delivers the characters beyond the Basic
/// Multilingual Plane (most emoji, some CJK) as two surrogate units in turn; `high` holds the first until the second
/// comes. A half that has no other half is dropped.
fn utf16_char(high: &mut Option<u16>, unit: u16) -> Option<char> {
    match unit {
        0xD800..=0xDBFF => {
            *high = Some(unit);
            None
        }
        0xDC00..=0xDFFF => {
            let first = high.take()?;
            char::decode_utf16([first, unit]).next()?.ok()
        }
        _ => {
            *high = None;
            char::from_u32(u32::from(unit))
        }
    }
}

thread_local! {
    static INPUT: RefCell<Option<Input>> = const { RefCell::new(None) };
}

static REGISTER: Once = Once::new();

/// Show the box. One at a time. Must be called on the thread that runs the dock's messages.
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
    let work = request.work;
    let margin = (8.0 * scale) as i32;
    let (x, y) = place_near(request.anchor, (w, h), work, margin);
    let glass = glass_panel(w, h, (x, y), scale);
    let title = text::render(
        &request.title,
        Font::ui((TITLE_PX * scale).round() as i32),
        (200, 205, 215),
    );

    // SAFETY: `GetModuleHandleW(None)` is this process's own module. `wc` and its class name outlive `RegisterClassW`,
    // and `proc` is an `extern "system"` window procedure.
    REGISTER.call_once(|| unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            lpszClassName: w!("RostodDockInput"),
            hCursor: LoadCursorW(None, IDC_IBEAM).unwrap_or_default(),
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
            w!("RostodDockInput"),
            w!("Rostod dock input"),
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
    INPUT.with(|i| {
        *i.borrow_mut() = Some(Input {
            edit: Edit::new(&request.initial, request.max),
            scale,
            glass,
            title,
            origin: (x, y),
            caret_on: true,
            high: None,
            on_done: Some(request.on_done),
        });
    });
    repaint(hwnd);
    // SAFETY: `hwnd` was just created on this thread and is still valid; these calls take no pointers.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        SetTimer(Some(hwnd), BLINK_TIMER, BLINK_MS, None);
    }
}

/// Whether the box is up.
pub fn is_open() -> bool {
    INPUT.with(|i| i.borrow().is_some())
}

/// Close the box if it is up, without accepting anything.
pub fn close() {
    if INPUT.with(|i| i.borrow().is_some()) {
        // SAFETY: `FindWindowW` is given a static class name and a null title. `DestroyWindow` acts only on windows of the
        // calling thread (the dock's, where the popups live) and fails harmlessly from any other.
        unsafe {
            if let Ok(h) = FindWindowW(w!("RostodDockInput"), windows::core::PCWSTR::null()) {
                let _ = KillTimer(Some(h), BLINK_TIMER);
                let _ = DestroyWindow(h);
            }
        }
        INPUT.with(|i| *i.borrow_mut() = None);
    }
}

/// Accept: close, then report the text.
fn accept() {
    let done = INPUT.with(|i| {
        let mut i = i.borrow_mut();
        let input = i.as_mut()?;
        Some((input.edit.text(), input.on_done.take()))
    });
    close();
    if let Some((text, Some(on_done))) = done {
        on_done(text);
    }
}

fn repaint(hwnd: HWND) {
    let frame = INPUT.with(|i| {
        let i = i.borrow();
        let input = i.as_ref()?;
        let s = input.scale;
        let mut img = input.glass.clone();
        if let Some(t) = &input.title {
            blit_over(&mut img, t, (PAD * s) as i32 - 2, (TITLE_Y * s) as i32, 1.0);
        }
        let field = (
            PAD * s,
            FIELD_Y * s,
            img.w as f32 - PAD * 2.0 * s,
            FIELD_H * s,
        );
        fill_rrect(&mut img, field, 10.0 * s, (255, 255, 255, 0x22));
        stroke_rrect(&mut img, field, 10.0 * s, 0.0, true, |_| {
            0x50 as f32 / 255.0
        });

        let font = Font::ui((TEXT_PX * s).round() as i32);
        let text = input.edit.text();
        let text_x = field.0 + FIELD_PAD * s;
        let (_, line_h) = text::measure("Ag", font);
        let text_y = field.1 + (field.3 - line_h as f32) / 2.0;
        if input.edit.selected {
            let (tw, _) = text::measure(&text, font);
            fill_rrect(
                &mut img,
                (
                    text_x - 2.0,
                    text_y - 1.0,
                    tw as f32 + 4.0,
                    line_h as f32 + 2.0,
                ),
                4.0 * s,
                (255, 150, 60, 0x90),
            );
        }
        if let Some(t) = text::render(&text, font, (255, 255, 255)) {
            blit_over(&mut img, &t, text_x as i32 - 2, text_y as i32 - 2, 1.0);
        }
        if input.caret_on && !input.edit.selected {
            let before: String = input.edit.chars[..input.edit.caret].iter().collect();
            let (cw, _) = text::measure(&before, font);
            fill_rrect(
                &mut img,
                (
                    text_x + cw as f32,
                    text_y,
                    (1.5 * s).max(1.0),
                    line_h as f32,
                ),
                0.5,
                (255, 255, 255, 0xE0),
            );
        }
        Some((img, input.origin))
    });
    if let Some((img, at)) = frame {
        present(hwnd, &img, at);
    }
}

fn edit(hwnd: HWND, change: impl FnOnce(&mut Edit)) {
    INPUT.with(|i| {
        if let Some(input) = i.borrow_mut().as_mut() {
            change(&mut input.edit);
            input.caret_on = true;
        }
    });
    repaint(hwnd);
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CHAR => {
            let typed = INPUT.with(|i| {
                i.borrow_mut()
                    .as_mut()
                    .and_then(|input| utf16_char(&mut input.high, wparam.0 as u16))
            });
            if let Some(c) = typed {
                edit(hwnd, |e| e.insert(c));
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u16;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            if key == VK_ESCAPE.0 {
                close();
            } else if key == VK_RETURN.0 {
                accept();
            } else if key == VK_BACK.0 {
                edit(hwnd, Edit::backspace);
            } else if key == VK_DELETE.0 {
                edit(hwnd, Edit::delete);
            } else if key == VK_LEFT.0 {
                edit(hwnd, Edit::left);
            } else if key == VK_RIGHT.0 {
                edit(hwnd, Edit::right);
            } else if key == VK_HOME.0 {
                edit(hwnd, Edit::home);
            } else if key == VK_END.0 {
                edit(hwnd, Edit::end);
            } else if ctrl && key == b'A' as u16 {
                edit(hwnd, Edit::select_all);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == BLINK_TIMER => {
            INPUT.with(|i| {
                if let Some(input) = i.borrow_mut().as_mut() {
                    input.caret_on = !input.caret_on;
                }
            });
            repaint(hwnd);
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
    fn a_character_beyond_the_basic_plane_comes_in_two_halves() {
        let mut high = None;
        assert_eq!(utf16_char(&mut high, u16::from(b'a')), Some('a'));
        // U+1F600 is D83D DE00.
        assert_eq!(utf16_char(&mut high, 0xD83D), None);
        assert_eq!(utf16_char(&mut high, 0xDE00), Some('\u{1F600}'));
        assert_eq!(high, None);
        // A second half alone, and a first half given up on, are nothing.
        assert_eq!(utf16_char(&mut high, 0xDE00), None);
        assert_eq!(utf16_char(&mut high, 0xD83D), None);
        assert_eq!(utf16_char(&mut high, u16::from(b'b')), Some('b'));
        assert_eq!(
            utf16_char(&mut high, 0xDE00),
            None,
            "the lone half was dropped"
        );
    }

    #[test]
    fn typing_replaces_the_selected_name_and_then_adds_at_the_caret() {
        let mut e = Edit::new("Music", 10);
        assert!(e.selected);
        e.insert('A');
        assert_eq!(e.text(), "A");
        e.insert('b');
        e.left();
        e.insert('x');
        assert_eq!(e.text(), "Axb");
        assert_eq!(e.caret, 2);
    }

    #[test]
    fn backspace_and_delete_work_either_side_of_the_caret() {
        let mut e = Edit::new("abc", 10);
        e.end();
        e.backspace();
        assert_eq!(e.text(), "ab");
        e.home();
        e.delete();
        assert_eq!(e.text(), "b");
        e.backspace();
        assert_eq!(e.text(), "b", "nothing before the caret");
        e.select_all();
        e.backspace();
        assert_eq!(e.text(), "");
    }

    #[test]
    fn the_line_stops_growing_at_its_limit_and_ignores_control_characters() {
        let mut e = Edit::new("", 3);
        for c in "abcd\r\t".chars() {
            e.insert(c);
        }
        assert_eq!(e.text(), "abc");
        assert_eq!(Edit::new("abcdef", 3).text(), "abc");
    }

    #[test]
    fn arrows_leave_the_selection_at_the_right_end() {
        let mut e = Edit::new("abc", 10);
        e.left();
        assert_eq!((e.caret, e.selected), (0, false));
        let mut e = Edit::new("abc", 10);
        e.right();
        assert_eq!((e.caret, e.selected), (3, false));
    }
}
