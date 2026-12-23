//! Shell actions behind an app's right-click menu: reveal the shortcut in its folder, or launch it elevated.

use std::fmt;
use std::os::windows::process::CommandExt;
use std::process::Command;

use rostod_core::apps::{AppEntry, Target};
use windows::core::HSTRING;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Why a shell action did not happen. [`Display`](fmt::Display) is a sentence fit for the user.
#[derive(Debug)]
pub enum ShellError {
    /// The shell would not take the request; `code` is its `SE_ERR_*` answer.
    Refused { action: String, code: isize },
    /// The app is not a shortcut, so there is no file to show or elevate. `wanted` finishes the sentence.
    NotAShortcut { name: String, wanted: &'static str },
    /// A helper program could not be started.
    Start {
        program: String,
        source: std::io::Error,
    },
}

impl fmt::Display for ShellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShellError::Refused { action, code } => {
                write!(
                    f,
                    "Windows could not {action}: {} ({code}).",
                    shell_error(*code)
                )
            }
            ShellError::NotAShortcut { name, wanted } => {
                write!(f, "{name} is not a shortcut, so it {wanted}.")
            }
            ShellError::Start { program, source } => {
                write!(f, "Windows could not start {program}: {source}.")
            }
        }
    }
}

impl std::error::Error for ShellError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ShellError::Start { source, .. } => Some(source),
            _ => None,
        }
    }
}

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
fn shell(verb: &str, file: &str, action: &str) -> Result<(), ShellError> {
    let code = shell_code(verb, file);
    if code > 32 {
        return Ok(());
    }
    Err(ShellError::Refused {
        action: action.to_string(),
        code,
    })
}

/// Open an app through the shell: a shortcut resolves its own target, and an AUMID opens from `shell:AppsFolder`.
pub fn launch(entry: &AppEntry) -> Result<(), ShellError> {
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
pub fn open_location(entry: &AppEntry) -> Result<(), ShellError> {
    let Target::Shortcut(path) = &entry.target else {
        return Err(ShellError::NotAShortcut {
            name: entry.name.clone(),
            wanted: "has no file to show",
        });
    };
    // `explorer.exe` is in the Windows folder, not `System32`.
    run(
        "explorer.exe",
        rostod_core::sys::windows("explorer.exe"),
        &[format!("/select,{}", path.display())],
    )
}

/// Launch the shortcut elevated; Windows shows the UAC prompt.
pub fn run_as_admin(entry: &AppEntry) -> Result<(), ShellError> {
    let Target::Shortcut(path) = &entry.target else {
        return Err(ShellError::NotAShortcut {
            name: entry.name.clone(),
            wanted: "cannot be elevated",
        });
    };
    let code = shell_code("runas", &path.display().to_string());
    // Declining the prompt comes back as an access-refused code. That is the user's answer, and the prompt already
    // told them, so it is not reported as a failure.
    if code > 32 || code == SE_ERR_ACCESSDENIED {
        return Ok(());
    }
    Err(ShellError::Refused {
        action: format!("start {} as administrator", entry.name),
        code,
    })
}

/// Open a web address in the default browser.
pub fn open_url(url: &str) -> Result<(), ShellError> {
    shell("open", url, "open the link")
}

/// Start `path` (named `program` in messages) with `args`, with no console window.
fn run(program: &str, path: std::path::PathBuf, args: &[String]) -> Result<(), ShellError> {
    // The caller names an absolute path under the Windows folder, so a planted executable beside Rostod is never
    // picked up by CreateProcess.
    Command::new(path)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|source| ShellError::Start {
            program: program.to_string(),
            source,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_failure_reads_as_a_sentence() {
        let refused = ShellError::Refused {
            action: "open Notes".to_string(),
            code: 2,
        };
        assert_eq!(
            refused.to_string(),
            "Windows could not open Notes: its files are missing (2)."
        );
        let not_a_shortcut = ShellError::NotAShortcut {
            name: "Calculator".to_string(),
            wanted: "cannot be elevated",
        };
        assert_eq!(
            not_a_shortcut.to_string(),
            "Calculator is not a shortcut, so it cannot be elevated."
        );
        let start = ShellError::Start {
            program: "explorer.exe".to_string(),
            source: std::io::Error::other("no such file"),
        };
        assert_eq!(
            start.to_string(),
            "Windows could not start explorer.exe: no such file."
        );
        assert!(std::error::Error::source(&start).is_some());
        assert!(std::error::Error::source(&refused).is_none());
    }

    #[test]
    fn a_tool_that_cannot_start_is_an_error_not_a_silent_nothing() {
        let missing = std::path::PathBuf::from(r"C:\no\such\rostod-tool.exe");
        let err = run("rostod-tool.exe", missing, &[]).unwrap_err();
        assert!(matches!(err, ShellError::Start { .. }));
        assert!(err
            .to_string()
            .starts_with("Windows could not start rostod-tool.exe"));
    }

    #[test]
    fn a_shell_code_is_named_or_called_a_refusal() {
        assert_eq!(shell_error(5), "access was refused");
        assert_eq!(shell_error(31), "nothing is registered to open it");
        assert_eq!(shell_error(1234), "the shell refused");
    }
}
