//! Which docked apps are running: the visible top-level windows, matched to dock entries, so the dock can mark
//! a running app and bring its window forward instead of starting a second copy.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use windows::core::{BOOL, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, PROPERTYKEY};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::ApplicationInstallationAndServicing::{
    MsiGetComponentPathW, MsiGetShortcutTargetW,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP, VK_MENU};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetForegroundWindow, GetWindow, GetWindowLongW,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
    ShowWindow, GWL_EXSTYLE, GW_OWNER, SW_RESTORE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

use rostod_core::apps::{AppEntry, Target};

/// One window a person would see on the taskbar.
pub struct Window {
    hwnd: isize,
    /// The program's file, lower-cased.
    exe: Option<String>,
    /// The AppUserModelID the window carries, lower-cased: how a Store app is told.
    aumid: Option<String>,
}

thread_local! {
    /// What each shortcut points at, by its path, kept while the shortcut is unchanged (its stamp).
    static TARGETS: RefCell<HashMap<String, (u64, Option<String>)>> = RefCell::new(HashMap::new());
}

/// The windows on the desktop now, topmost first.
pub fn scan() -> Vec<Window> {
    let mut found: Vec<Window> = Vec::new();
    // SAFETY: the callback runs inside `EnumWindows` on this thread, and `found` outlives the call.
    unsafe {
        let _ = EnumWindows(
            Some(collect),
            LPARAM(&mut found as *mut Vec<Window> as isize),
        );
    }
    found
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the `&mut Vec<Window>` `scan` passed, alive for the whole enumeration.
    let found = unsafe { &mut *(lparam.0 as *mut Vec<Window>) };
    if let Some(window) = describe(hwnd) {
        found.push(window);
    }
    BOOL(1)
}

/// The window, if it is one that shows on the taskbar.
fn describe(hwnd: HWND) -> Option<Window> {
    // SAFETY: plain queries about a window handle, which may be stale but is only ever read; each buffer is the
    // length it is told.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) == 0 {
            return None;
        }
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.is_invalid());
        if style & WS_EX_TOOLWINDOW.0 != 0 && style & WS_EX_APPWINDOW.0 == 0 {
            return None;
        }
        if owned && style & WS_EX_APPWINDOW.0 == 0 {
            return None;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return None;
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == std::process::id() {
            return None;
        }
        Some(Window {
            hwnd: hwnd.0 as isize,
            exe: exe_of(pid),
            aumid: aumid_of(hwnd).or_else(|| package_aumid(pid)),
        })
    }
}

fn exe_of(pid: u32) -> Option<String> {
    // SAFETY: the process handle is closed before returning; `buffer` and `length` agree.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
        .is_ok();
        let _ = CloseHandle(process);
        ok.then(|| String::from_utf16_lossy(&buffer[..length as usize]).to_lowercase())
    }
}

/// The AppUserModelID of a packaged app's process. Many Store apps draw their own window, which carries no ID.
fn package_aumid(pid: u32) -> Option<String> {
    // SAFETY: the process handle is closed before returning; `buffer` and `length` agree.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 256];
        let mut length = buffer.len() as u32;
        let status =
            GetApplicationUserModelId(process, &mut length, Some(PWSTR(buffer.as_mut_ptr())));
        let _ = CloseHandle(process);
        // zero is success; the usual failure is a plain desktop program with no package
        (status.0 == 0 && length > 1)
            .then(|| String::from_utf16_lossy(&buffer[..length as usize - 1]).to_lowercase())
    }
}

fn aumid_of(hwnd: HWND) -> Option<String> {
    // System.AppUserModel.ID
    let key = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
        pid: 5,
    };
    // SAFETY: the store is used here only; the string the conversion allocates is copied, then freed with
    // `CoTaskMemFree` through the PROPVARIANT's own clearing.
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let mut value = store.GetValue(&key).ok()?;
        let text = PropVariantToStringAlloc(&value).ok().and_then(|wide| {
            let text = wide.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(wide.0 as *const _));
            text
        });
        let _ = PropVariantClear(&mut value);
        text.filter(|text| !text.is_empty())
            .map(|text| text.to_lowercase())
    }
}

/// The program a shortcut starts, lower-cased, remembered until the shortcut changes.
fn target_exe(entry: &AppEntry, path: &Path) -> Option<String> {
    let stamp = entry.stamp();
    let name = path.to_string_lossy().to_string();
    if let Some(known) = TARGETS.with(|t| {
        t.borrow()
            .get(&name)
            .filter(|(at, _)| *at == stamp)
            .map(|(_, exe)| exe.clone())
    }) {
        return known;
    }
    let exe = crate::icons::shortcut_target(path)
        .map(|exe| exe.to_string_lossy().to_lowercase())
        // an installer's shortcut names its icon (a `.ico`, or an `.exe` kept in the installer's folder), not its program; the installer knows the program
        .filter(|exe| !exe.ends_with(".ico") && !exe.contains(r"\installer\{"))
        .or_else(|| installed_target(path));
    TARGETS.with(|t| t.borrow_mut().insert(name, (stamp, exe.clone())));
    exe
}

/// The program a Windows Installer shortcut starts: the shortcut names a product and a component, and the installer
/// says where that component's file is.
fn installed_target(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let (mut product, mut feature, mut component) = ([0u16; 39], [0u16; 39], [0u16; 39]);
    // SAFETY: `wide` is NUL-terminated; each id buffer is the 39 characters the installer writes; `file` and `length` agree.
    unsafe {
        if MsiGetShortcutTargetW(
            PCWSTR(wide.as_ptr()),
            Some(PWSTR(product.as_mut_ptr())),
            Some(PWSTR(feature.as_mut_ptr())),
            Some(PWSTR(component.as_mut_ptr())),
        ) != 0
        {
            return None;
        }
        let mut file = [0u16; 1024];
        let mut length = file.len() as u32;
        MsiGetComponentPathW(
            PCWSTR(product.as_ptr()),
            PCWSTR(component.as_ptr()),
            Some(PWSTR(file.as_mut_ptr())),
            Some(&mut length),
        );
        let file = String::from_utf16_lossy(&file[..(length as usize).min(file.len())]);
        let file = file.trim_end_matches('\0').to_lowercase();
        file.ends_with(".exe").then_some(file)
    }
}

/// Whether a running program is the one a shortcut names. Some apps keep a small starter where the shortcut points
/// and run the real program from a folder beside it (Discord's `app-1.0.9275`), so the same file name further down
/// the starter's folder counts.
fn same_program(wanted: &str, running: &str) -> bool {
    if wanted == running {
        return true;
    }
    let (Some((folder, name)), Some((_, running_name))) =
        (wanted.rsplit_once('\\'), running.rsplit_once('\\'))
    else {
        return false;
    };
    name == running_name && running.starts_with(&format!("{folder}\\"))
}

impl Window {
    fn belongs_to(&self, entry: &AppEntry) -> bool {
        match &entry.target {
            Target::Aumid(aumid) => self
                .aumid
                .as_ref()
                .is_some_and(|mine| mine.eq_ignore_ascii_case(aumid)),
            Target::Shortcut(path) => {
                // an app that names itself (a Store app's own shortcut) is told by that name first
                let exe = target_exe(entry, path);
                matches!((&exe, &self.exe), (Some(want), Some(have)) if same_program(want, have))
            }
        }
    }
}

/// The keys of those of `entries` that have a window in `windows`.
pub fn running_keys(windows: &[Window], entries: &[AppEntry]) -> HashSet<String> {
    entries
        .iter()
        .filter(|entry| windows.iter().any(|window| window.belongs_to(entry)))
        .map(|entry| entry.key.clone())
        .collect()
}

/// Bring one of `entry`'s windows to the front: the topmost, or, when that one is already in front, the next, so
/// that clicking again goes round an app's windows. False if the app has no window.
pub fn focus(entry: &AppEntry) -> bool {
    let windows = scan();
    let mine: Vec<isize> = windows
        .iter()
        .filter(|window| window.belongs_to(entry))
        .map(|window| window.hwnd)
        .collect();
    if mine.is_empty() {
        return false;
    }
    // SAFETY: calls on window handles that were visible a moment ago; a stale one just makes them fail.
    unsafe {
        let front = GetForegroundWindow().0 as isize;
        let pick = match mine.iter().position(|&hwnd| hwnd == front) {
            Some(at) => mine[(at + 1) % mine.len()],
            None => mine[0],
        };
        let hwnd = HWND(pick as *mut _);
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if !SetForegroundWindow(hwnd).as_bool() {
            // Windows refuses a program that was not the last to get input; a tap of Alt makes it willing.
            keybd_event(VK_MENU.0 as u8, 0, Default::default(), 0);
            keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
            let _ = SetForegroundWindow(hwnd);
        }
        let _ = BringWindowToTop(hwnd);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Diagnostic, run by hand: which open windows no Start Menu app matches.
    /// `cargo test -p rostod-windows unmatched -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn unmatched_windows() {
        // SAFETY: starts COM on this thread for the shell calls below.
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        let mut entries = rostod_core::apps::build_index();
        entries.extend(rostod_core::apps::store_apps());
        for window in scan() {
            let hits: Vec<&str> = entries
                .iter()
                .filter(|entry| window.belongs_to(entry))
                .map(|entry| entry.name.as_str())
                .collect();
            println!(
                "{} | exe={:?} | aumid={:?} | {:?}",
                if hits.is_empty() {
                    "NO MATCH"
                } else {
                    "match   "
                },
                window.exe,
                window.aumid,
                hits
            );
        }
    }
}

#[cfg(test)]
mod program_tests {
    use super::same_program;

    #[test]
    fn a_starter_stands_for_the_program_it_runs_from_a_folder_beside_it() {
        let starter = r"c:\users\me\appdata\local\discord\discord.exe";
        assert!(same_program(starter, starter));
        assert!(same_program(
            starter,
            r"c:\users\me\appdata\local\discord\app-1.0.9275\discord.exe"
        ));
        assert!(!same_program(
            starter,
            r"c:\users\me\appdata\local\discord\app-1.0.9275\other.exe"
        ));
        assert!(!same_program(
            starter,
            r"c:\users\me\appdata\local\discordx\discord.exe"
        ));
    }
}
