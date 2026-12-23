//! Shell actions behind an app's right-click menu: reveal the shortcut in its folder, or launch it elevated.

use std::os::windows::process::CommandExt;
use std::process::Command;

use rostod_core::apps::{AppEntry, Target};
use windows::core::HSTRING;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Open an app through the shell: a shortcut resolves its own target, and an
/// AUMID opens from `shell:AppsFolder`. Unlike handing the path to a spawned
/// `explorer.exe`, this reports whether Windows took the request, so a click
/// that opens nothing can say why rather than fail in silence.
pub fn launch(entry: &AppEntry) -> Result<(), String> {
    let verb = HSTRING::from("open");
    let file = HSTRING::from(entry.parsing_name());

    // The return value is a legacy HINSTANCE: above 32 is a success, anything
    // else is one of the shell's SE_ERR_* codes.
    // SAFETY: `verb` and `file` are NUL-terminated and outlive the call; a null window, parameters and directory are allowed.
    let result = unsafe { ShellExecuteW(None, &verb, &file, None, None, SW_SHOWNORMAL) };
    let code = result.0 as isize;
    if code > 32 {
        return Ok(());
    }
    Err(format!(
        "Windows could not open {}: {} ({code}).",
        entry.name,
        shell_error(code)
    ))
}

fn shell_error(code: isize) -> &'static str {
    match code {
        0 => "out of memory",
        2 | 3 => "its files are missing",
        5 => "access was refused",
        31 => "nothing is registered to open it",
        32 => "a required DLL is missing",
        _ => "the shell refused",
    }
}

/// Open the Start Menu folder holding the shortcut, with it selected.
pub fn open_location(entry: &AppEntry) -> bool {
    let Target::Shortcut(path) = &entry.target else {
        return false;
    };
    run("explorer.exe", &[format!("/select,{}", path.display())])
}

/// Launch the shortcut elevated; Windows shows the UAC prompt. False if the shell did not take the request
/// (including a declined prompt).
pub fn run_as_admin(entry: &AppEntry) -> bool {
    let Target::Shortcut(path) = &entry.target else {
        return false;
    };
    let verb = HSTRING::from("runas");
    let file = HSTRING::from(path.as_os_str());
    // SAFETY: both strings outlive the call, and a null window, parameters and directory are allowed.
    let result = unsafe { ShellExecuteW(None, &verb, &file, None, None, SW_SHOWNORMAL) };
    result.0 as isize > 32
}

/// Open a web address in the default browser.
pub fn open_url(url: &str) -> bool {
    let verb = HSTRING::from("open");
    let file = HSTRING::from(url);
    // SAFETY: `verb` and `file` are NUL-terminated and outlive the call; a null window, parameters and directory are allowed.
    let result = unsafe { ShellExecuteW(None, &verb, &file, None, None, SW_SHOWNORMAL) };
    result.0 as isize > 32
}

fn run(program: &str, args: &[String]) -> bool {
    // Every caller names a System32 tool; resolve it so a planted executable
    // beside Rostod is never picked up by CreateProcess.
    Command::new(rostod_core::sys::system32(program))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
}
