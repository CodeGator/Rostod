//! Check for updates: a glass window that says what version is running, asks GitHub for the latest, and offers to
//! download and install it (or, for a copy that was not installed, the release's page). Laid out like Dunbrec's
//! window of the same name. What it shows and does is in `updates`; this draws it and takes the clicks.

use std::cell::RefCell;
use std::sync::Once;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, KillTimer, LoadCursorW,
    RegisterClassW, SetForegroundWindow, SetTimer, ShowWindow, IDC_ARROW, SW_SHOW, WM_DESTROY,
    WM_KEYDOWN, WM_LBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use crate::dockabout::{ink, Action, Flow, Laid, DIM, WHITE};
use crate::dockmenu::glass_panel;
use crate::dockpaint::fill_rrect;
use crate::dockwin::present;
use crate::monitors::WorkArea;
use crate::text::{self, Font};
use crate::updates::{self, Check, Problem, Setup, State};
use crate::{context, log, notice, tray};

// Metrics in points.
const WIDTH: f32 = 460.0;
const HEIGHT: f32 = 380.0;
const PAD: f32 = 22.0;
const HEAD_Y: f32 = 16.0;
const BODY_Y: f32 = 58.0;
const BUTTON_H: f32 = 30.0;
const BUTTON_GAP: f32 = 10.0;
/// How often the window looks for an answer or progress, while one is awaited (milliseconds).
const TICK_MS: u32 = 100;
const TIMER: usize = 1;

/// The colours of news, of good news and of trouble.
const NEWS: (u8, u8, u8) = (240, 180, 80);
const GOOD: (u8, u8, u8) = (110, 200, 130);
const TROUBLE: (u8, u8, u8) = (230, 120, 110);

type Rect = (f32, f32, f32, f32);

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pressed {
    UpdateNow,
    DownloadPage,
    CancelDownload,
    CheckAgain,
    Close,
}

#[derive(Clone, Debug)]
struct Button {
    rect: Rect,
    label: &'static str,
    enabled: bool,
    what: Pressed,
}

/// What the window shows for the state of the check: the text, a progress bar (its place and how full it is) and
/// the buttons, all in px from the window's top left (the text starts below the title).
struct Content {
    laid: Laid,
    bar: Option<(Rect, f32)>,
    buttons: Vec<Button>,
}

/// A row of buttons from `x` at height `y`, as wide as their labels.
fn row(items: &[(&'static str, bool, Pressed)], x: f32, y: f32, scale: f32) -> Vec<Button> {
    let font = Font::ui((12.5 * scale).round() as i32).bold();
    let mut at = x;
    items
        .iter()
        .map(|&(label, enabled, what)| {
            let width = text::measure(label, font).0 as f32 + 28.0 * scale;
            let button = Button {
                rect: (at, y, width, BUTTON_H * scale),
                label,
                enabled,
                what,
            };
            at += width + BUTTON_GAP * scale;
            button
        })
        .collect()
}

/// Lay out the window for `check` in a window `w` by `h` px.
fn content(check: &Check, setup: &Setup, w: f32, h: f32, scale: f32) -> Content {
    let left = PAD * scale;
    let inner = w - 2.0 * left;
    let mut f = Flow::new(inner, scale);
    f.y = BODY_Y * scale;
    let mut bar = None;
    let mut actions: Vec<(&'static str, bool, Pressed)> = Vec::new();
    let say = |f: &mut Flow, text: &str, rgb, points| {
        f.text(text, points, false, rgb, Action::None, 0.0, false);
    };

    say(
        &mut f,
        &format!("You have Rostod {}.", updates::CURRENT),
        WHITE,
        13.5,
    );
    f.gap(8.0);
    let trouble = |f: &mut Flow, problem: &Problem| {
        say(f, &problem.text, TROUBLE, 13.0);
        if let Some(detail) = &problem.detail {
            f.gap(4.0);
            say(f, detail, DIM, 11.0);
        }
    };
    match &check.state {
        State::Asking(_) => say(&mut f, "Looking for a newer version\u{2026}", DIM, 13.0),
        State::Answered(Err(problem)) => trouble(&mut f, problem),
        State::Answered(Ok(release)) | State::Downloading(release, _) => {
            if release.is_newer() {
                say(
                    &mut f,
                    &format!(
                        "A new version is available: Rostod {}.",
                        release.version.text()
                    ),
                    NEWS,
                    13.0,
                );
                if !release.notes.is_empty() {
                    f.gap(6.0);
                    // A long list of changes is cut to the room there is.
                    let room = ((h - f.y) / scale - 150.0).max(40.0);
                    let lines: Vec<&str> = release.notes.lines().collect();
                    let mut notes = String::new();
                    let line = 15.0;
                    for text in lines.iter().take((room / line) as usize) {
                        notes.push_str(text);
                        notes.push('\n');
                    }
                    say(&mut f, notes.trim_end(), DIM, 11.5);
                }
                f.gap(10.0);
                if let Some((done, total)) = check.progress() {
                    let part = if total == 0 {
                        0.0
                    } else {
                        (done as f32 / total as f32).min(1.0)
                    };
                    let rect = (left, f.y, inner, 16.0 * scale);
                    bar = Some((rect, part));
                    f.y += 16.0 * scale;
                    f.gap(4.0);
                    say(
                        &mut f,
                        &format!("Downloading\u{2026} {:.0}%", part * 100.0),
                        DIM,
                        11.5,
                    );
                    actions.push(("Cancel", true, Pressed::CancelDownload));
                } else {
                    if setup.installed {
                        actions.push(("Update now", true, Pressed::UpdateNow));
                    }
                    actions.push(("Open the download page", true, Pressed::DownloadPage));
                }
                if let Some(problem) = &check.problem {
                    f.gap(8.0);
                    trouble(&mut f, problem);
                }
            } else {
                say(
                    &mut f,
                    &format!(
                        "Rostod is up to date (the newest version is {}).",
                        release.version.text()
                    ),
                    GOOD,
                    13.0,
                );
            }
        }
    }
    let laid = f.finish();
    let mut buttons = row(&actions, left, laid.height + 12.0 * scale, scale);
    let idle = matches!(check.state, State::Answered(_));
    let foot = h - (PAD + BUTTON_H) * scale;
    buttons.extend(row(
        &[
            ("Check again", idle, Pressed::CheckAgain),
            ("Close", true, Pressed::Close),
        ],
        left,
        foot,
        scale,
    ));
    Content { laid, bar, buttons }
}

struct Box_ {
    scale: f32,
    w: i32,
    h: i32,
    origin: (i32, i32),
    glass: crate::glass::Bgra,
    check: Check,
    setup: Setup,
    /// The buttons as last drawn, for clicks.
    buttons: Vec<Button>,
}

thread_local! {
    static BOX: RefCell<Option<Box_>> = const { RefCell::new(None) };
}

static REGISTER: Once = Once::new();

/// What to show and where.
pub struct Request {
    pub scale: f32,
    pub work: WorkArea,
}

/// Show the window, centred on the work area, and start asking GitHub. One at a time. Must be called on the dock's
/// thread.
pub fn show(request: Request) {
    close();
    let scale = if request.scale > 0.1 {
        request.scale
    } else {
        1.0
    };
    let w = ((WIDTH * scale).ceil() as i32).min(request.work.w - 40);
    let h = ((HEIGHT * scale).ceil() as i32).min(request.work.h - 40);
    let x = request.work.x + (request.work.w - w) / 2;
    let y = request.work.y + (request.work.h - h) / 2;
    let glass = glass_panel(w, h, (x, y), scale);
    let setup = Setup::default();
    let check = Check::start(&setup.latest, setup.strict);

    // SAFETY: `GetModuleHandleW(None)` is this process's own module. `wc` and its class name outlive `RegisterClassW`,
    // and `proc` is an `extern "system"` window procedure.
    REGISTER.call_once(|| unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            lpszClassName: w!("RostodDockUpdate"),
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
            w!("RostodDockUpdate"),
            w!("Check for updates"),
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
            check,
            setup,
            buttons: Vec::new(),
        });
    });
    repaint(hwnd);
    // SAFETY: `hwnd` was just created on this thread and is still valid; the timer posts `WM_TIMER` to it.
    unsafe {
        SetTimer(Some(hwnd), TIMER, TICK_MS, None);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Whether the window is up.
pub fn is_open() -> bool {
    BOX.with(|b| b.borrow().is_some())
}

/// Close the window if it is up. A download that was under way is stopped.
pub fn close() {
    if BOX.with(|b| b.borrow().is_some()) {
        // SAFETY: `FindWindowW` is given a static class name and a null title. `DestroyWindow` acts only on windows of the
        // calling thread (the dock's, where the popups live) and fails harmlessly from any other.
        unsafe {
            if let Ok(h) = FindWindowW(w!("RostodDockUpdate"), windows::core::PCWSTR::null()) {
                let _ = DestroyWindow(h);
            }
        }
        BOX.with(|b| *b.borrow_mut() = None);
    }
}

fn repaint(hwnd: HWND) {
    let frame = BOX.with(|b| {
        let mut b = b.borrow_mut();
        let b = b.as_mut()?;
        let s = b.scale;
        let mut img = b.glass.clone();

        let font = Font::ui((12.0 * s).round() as i32).bold();
        let name = "CHECK FOR UPDATES";
        let (tw, th) = text::measure(name, font);
        ink(
            &mut img,
            font,
            WHITE,
            name,
            (b.w as f32 - tw as f32) / 2.0,
            HEAD_Y * s + (30.0 * s - th as f32) / 2.0,
        );

        let shown = content(&b.check, &b.setup, b.w as f32, b.h as f32, s);
        for run in &shown.laid.runs {
            ink(
                &mut img,
                run.font,
                run.rgb,
                &run.text,
                run.x + PAD * s,
                run.y,
            );
        }
        let buttons = shown.buttons;
        if let Some((rect, part)) = shown.bar {
            fill_rrect(&mut img, rect, rect.3 / 2.0, (255, 255, 255, 0x20));
            if part > 0.0 {
                let full = (rect.0, rect.1, (rect.2 * part).max(rect.3), rect.3);
                fill_rrect(&mut img, full, rect.3 / 2.0, (255, 190, 90, 0xE0));
            }
        }
        for button in &buttons {
            let alpha = if button.enabled { 0x28 } else { 0x0C };
            fill_rrect(&mut img, button.rect, 8.0 * s, (255, 255, 255, alpha));
            let font = Font::ui((12.5 * s).round() as i32).bold();
            let (tw, th) = text::measure(button.label, font);
            ink(
                &mut img,
                font,
                if button.enabled { WHITE } else { DIM },
                button.label,
                button.rect.0 + (button.rect.2 - tw as f32) / 2.0,
                button.rect.1 + (button.rect.3 - th as f32) / 2.0 - 1.0 * s,
            );
        }
        b.buttons = buttons;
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

/// The installer is here: start the helper and let Rostod go, so that it can be replaced. If the helper cannot be
/// started, nothing is changed and the window says why.
fn install(ready: updates::Ready) {
    let started = BOX.with(|b| {
        let mut b = b.borrow_mut();
        let b = b.as_mut()?;
        let launch = b.setup.launch;
        let result =
            updates::install::prepare(&ready).and_then(|(helper, job)| launch(&helper, &job));
        Some(match result {
            Ok(()) => true,
            Err(why) => {
                updates::discard(&ready);
                b.check.back_with(Problem::with(
                    "Rostod could not start the update. Nothing was installed.",
                    why,
                ));
                false
            }
        })
    });
    if started == Some(true) {
        // The helper waits for this process to end.
        close();
        tray::quit();
    }
}

/// A click at (`x`, `y`): a button, if one was hit.
fn click(hwnd: HWND, x: f32, y: f32) {
    let pressed = BOX.with(|b| {
        let b = b.borrow();
        let b = b.as_ref()?;
        b.buttons
            .iter()
            .find(|button| button.enabled && inside(button.rect, x, y))
            .map(|button| button.what)
    });
    let Some(pressed) = pressed else { return };
    if pressed == Pressed::Close {
        close();
        return;
    }
    BOX.with(|b| {
        let mut b = b.borrow_mut();
        let Some(b) = b.as_mut() else { return };
        match pressed {
            Pressed::UpdateNow => {
                let setup = std::mem::take(&mut b.setup);
                b.check.update_now(&setup);
                b.setup = setup;
            }
            Pressed::DownloadPage => {
                let latest = match &b.check.state {
                    State::Answered(Ok(release)) | State::Downloading(release, _) => {
                        Some(release.version)
                    }
                    _ => None,
                };
                if let Some(latest) = latest {
                    if let Err(why) = context::open_url(&updates::page_of(latest)) {
                        log::note("opening the release page", &why);
                        notice::show(why.to_string());
                    }
                }
            }
            Pressed::CancelDownload => b.check.cancel_download(),
            Pressed::CheckAgain => b.check = Check::start(&b.setup.latest, b.setup.strict),
            Pressed::Close => {}
        }
    });
    repaint(hwnd);
}

/// Look for what has arrived: an answer, progress, or a finished download. The window is drawn again whenever
/// something was awaited, so the answer itself is shown as well as the progress before it.
fn tick(hwnd: HWND) {
    // None: nothing was awaited. Some(None): something was, and it may have arrived. Some(Some): an installer.
    let awaited = BOX.with(|b| {
        let mut b = b.borrow_mut();
        let b = b.as_mut()?;
        if !b.check.busy() {
            return None;
        }
        Some(b.check.receive())
    });
    match awaited {
        Some(Some(ready)) => install(ready),
        Some(None) => repaint(hwnd),
        None => {}
    }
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
            click(hwnd, x, y);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER => {
            tick(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                close();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: `hwnd` is this window, which is going; the timer was set on it.
            let _ = unsafe { KillTimer(Some(hwnd), TIMER) };
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::Release;

    fn answered(version: &str) -> Check {
        Check {
            state: State::Answered(Ok(Release {
                version: updates::Version::parse(version).unwrap(),
                notes: "Better docks.\nFewer bugs.".into(),
            })),
            problem: None,
        }
    }

    fn setup(installed: bool) -> Setup {
        Setup {
            installed,
            ..Setup::default()
        }
    }

    fn said(content: &Content) -> String {
        content
            .laid
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn labels(content: &Content) -> Vec<&'static str> {
        content.buttons.iter().map(|b| b.label).collect()
    }

    #[test]
    fn a_newer_version_offers_to_update_if_this_copy_was_installed() {
        let shown = content(&answered("999.0.0"), &setup(true), 460.0, 380.0, 1.0);
        let text = said(&shown);
        assert!(text.contains("A new version is available: Rostod 999.0.0."));
        assert!(text.contains("Better docks."), "the notes are shown");
        assert_eq!(
            labels(&shown),
            [
                "Update now",
                "Open the download page",
                "Check again",
                "Close"
            ]
        );
        // any other copy is offered the page only
        let shown = content(&answered("999.0.0"), &setup(false), 460.0, 380.0, 1.0);
        assert_eq!(
            labels(&shown),
            ["Open the download page", "Check again", "Close"]
        );
    }

    #[test]
    fn the_newest_version_says_so_and_offers_nothing_to_install() {
        let shown = content(&answered(updates::CURRENT), &setup(true), 460.0, 380.0, 1.0);
        assert!(said(&shown).contains("is up to date"));
        assert_eq!(labels(&shown), ["Check again", "Close"]);
        assert!(shown.bar.is_none());
    }

    #[test]
    fn a_failed_check_says_why_and_can_be_tried_again() {
        let check = Check {
            state: State::Answered(Err(Problem::with("Could not reach GitHub.", "why"))),
            problem: None,
        };
        let shown = content(&check, &setup(true), 460.0, 380.0, 1.0);
        let text = said(&shown);
        assert!(text.contains("Could not reach GitHub.") && text.contains("why"));
        let again = shown.buttons.iter().find(|b| b.what == Pressed::CheckAgain);
        assert!(again.is_some_and(|b| b.enabled));
    }

    #[test]
    fn while_asking_the_only_choice_is_to_close() {
        let check = Check::start("http://127.0.0.1:1/", false);
        let shown = content(&check, &setup(true), 460.0, 380.0, 1.0);
        assert!(said(&shown).contains("Looking for"));
        let again = shown.buttons.iter().find(|b| b.what == Pressed::CheckAgain);
        assert!(again.is_some_and(|b| !b.enabled), "no second question yet");
        assert!(shown.buttons.iter().any(|b| b.what == Pressed::Close));
    }

    #[test]
    fn every_button_is_inside_the_window() {
        let shown = content(&answered("999.0.0"), &setup(true), 460.0, 380.0, 1.0);
        for button in &shown.buttons {
            let (x, y, w, h) = button.rect;
            assert!(
                x >= 0.0 && x + w <= 460.0 && y >= 0.0 && y + h <= 380.0,
                "{}",
                button.label
            );
        }
    }
}
