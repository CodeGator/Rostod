//! Shell actions behind an app's right-click menu: reveal the shortcut in its folder, or launch it elevated.

use std::os::windows::process::CommandExt;
use std::process::Command;

use rostod_core::apps::{AppEntry, Target};
use windows::core::HSTRING;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What the shell hands back for an `access refused`, which is also what a declined UAC prompt looks like.
const SE_ERR_ACCESSDENIED: isize = 5;

/// Ask the shell to `verb` (`open`, `runas`) `file`, and give back the code it answered with.
///
/// The return value is a legacy `HINSTANCE`: above 32 is a success, anything else is one of the shell's `SE_ERR_*`
/// codes. A click that opens nothing can therefore say why rather than fail in silence.
fn shell_code(verb: &str, file: &str) -> isize {
    let verb = HSTRING::from(verb);
    let file = HSTRING::from(file);
    // SAFETY: `verb` and `file` are NUL-terminated and outlive the call; a null window, parameters and directory are allowed.
    let result = unsafe { ShellExecuteW(None, &verb, &file, None, None, SW_SHOWNORMAL) };
    result.0 as isize
}

/// [`shell_code`], with a sentence for the user if the shell would not.
fn shell(verb: &str, file: &str, what: &str) -> Result<(), String> {
    let code = shell_code(verb, file);
    if code > 32 {
        return Ok(());
    }
    Err(refused(what, code))
}

/// The sentence for a shell code that was not a success.
fn refused(what: &str, code: isize) -> String {
    format!("Windows could not {what}: {} ({code}).", shell_error(code))
}

/// Open an app through the shell: a shortcut resolves its own target, and an AUMID opens from `shell:AppsFolder`.
pub fn launch(entry: &AppEntry) -> Result<(), String> {
    shell(
        "open",
        &entry.parsing_name(),
        &format!("open {}", entry.name),
    )
}

fn shell_error(code: isize) -> &'static str {
    match code {
        0 => "out of memory",
        2 | 3 => "its files are missing",
        SE_ERR_ACCESSDENIED => "access was refused",
        31 => "nothing is registered to open it",
        32 => "a required DLL is missing",
        _ => "the shell refused",
    }
}

/// Open the Start Menu folder holding the shortcut, with it selected.
pub fn open_location(entry: &AppEntry) -> Result<(), String> {
    let Target::Shortcut(path) = &entry.target else {
        return Err(format!(
            "{} is not a shortcut, so it has no file.",
            entry.name
        ));
    };
    run("explorer.exe", &[format!("/select,{}", path.display())])
}

/// Launch the shortcut elevated; Windows shows the UAC prompt.
pub fn run_as_admin(entry: &AppEntry) -> Result<(), String> {
    let Target::Shortcut(path) = &entry.target else {
        return Err(format!(
            "{} is not a shortcut, so it cannot be elevated.",
            entry.name
        ));
    };
    let code = shell_code("runas", &path.display().to_string());
    // Declining the prompt comes back as an access-refused code. That is the user's answer, and the prompt already
    // told them, so it is not reported as a failure.
    if code > 32 || code == SE_ERR_ACCESSDENIED {
        return Ok(());
    }
    Err(refused(
        &format!("start {} as administrator", entry.name),
        code,
    ))
}

/// Open a web address in the default browser.
pub fn open_url(url: &str) -> Result<(), String> {
    shell("open", url, "open the link")
}

fn run(program: &str, args: &[String]) -> Result<(), String> {
    // Every caller names a System32 tool; resolve it so a planted executable
    // beside Rostod is never picked up by CreateProcess.
    Command::new(rostod_core::sys::system32(program))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|why| format!("Windows could not start {program}: {why}."))
}
