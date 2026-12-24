#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::Path;

#[cfg(debug_assertions)]
use rostod_core::apps;
use rostod_windows::dockwin::Dock;
use rostod_windows::updates::install::{self, AFTER, INSTALL};
#[cfg(debug_assertions)]
use rostod_windows::{icon, icons};
use rostod_windows::{notice, single, startup, taskbar, tray};

/// What Rostod was started to do, from its command line.
///
/// The three tools for developers (`--scan`, `--write-icon`, `--icons`) are in debug builds only: a release is a
/// program with no console, where they could print nowhere, and an installed Rostod has no use for them.
#[derive(Debug, PartialEq, Eq)]
enum Mode {
    /// `--scan`: print the discovered app index and exit.
    #[cfg(debug_assertions)]
    Scan,
    /// `--write-icon <file>`: write the app's icon file (`assets/rostod.ico`) and exit.
    #[cfg(debug_assertions)]
    WriteIcon(String),
    /// `--icons`: report which apps yield a real icon, and how many came from the disk cache.
    #[cfg(debug_assertions)]
    Icons,
    /// `--install-update <job>`: the update's helper, a copy of this program, run from the temporary files, that waits
    /// for Rostod to close, installs the new version and starts it. It is never a dock. The job is missing if the
    /// command line did not give one.
    InstallUpdate(Option<String>),
    /// The dock itself. `after_update` is the report of an update, when the helper started this copy after one.
    Dock { after_update: Option<String> },
}

impl Mode {
    /// The mode `args` (without the program's own name) ask for. The first of the tools below to be named wins.
    fn of(args: &[String]) -> Mode {
        #[cfg(debug_assertions)]
        let has = |flag: &str| args.iter().any(|a| a == flag);
        // What follows `flag`, if `flag` is there at all.
        let after = |flag: &str| {
            args.iter()
                .position(|a| a == flag)
                .map(|at| args.get(at + 1).cloned())
        };
        #[cfg(debug_assertions)]
        {
            if has("--scan") {
                return Mode::Scan;
            }
            if let Some(file) = after("--write-icon") {
                return Mode::WriteIcon(file.unwrap_or_else(|| "rostod.ico".into()));
            }
            if has("--icons") {
                return Mode::Icons;
            }
        }
        if let Some(job) = after(INSTALL) {
            Mode::InstallUpdate(job)
        } else {
            Mode::Dock {
                after_update: after(AFTER).flatten(),
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match Mode::of(&args) {
        #[cfg(debug_assertions)]
        Mode::Scan => scan(),
        #[cfg(debug_assertions)]
        Mode::WriteIcon(file) => write_icon(&file),
        #[cfg(debug_assertions)]
        Mode::Icons => report_icons(),
        Mode::InstallUpdate(job) => {
            if let Some(job) = job {
                install::run_helper(Path::new(&job));
            }
        }
        Mode::Dock { after_update } => run_dock(&args, after_update.as_deref()),
    }
}

#[cfg(debug_assertions)]
fn scan() {
    let index = apps::build_index();
    for entry in &index {
        println!(
            "{:<40} {:<10} {}",
            entry.name,
            entry.category().label(),
            entry.target_label()
        );
    }
    println!("\n{} apps indexed", index.len());
}

#[cfg(debug_assertions)]
fn write_icon(file: &str) {
    match icon::write_ico(Path::new(file)) {
        Ok(()) => println!("wrote {file}"),
        Err(err) => eprintln!("could not write {file}: {err}"),
    }
}

#[cfg(debug_assertions)]
fn report_icons() {
    let index = apps::build_index();
    let store = apps::store_apps();
    let (mut ok, mut cached, mut missing) = (0, 0, 0);
    for entry in index.iter().chain(store.iter()) {
        match icons::warm(entry) {
            Ok((w, h, hit)) => {
                ok += 1;
                if hit {
                    cached += 1;
                }
                println!(
                    "ok    {:<40} {}x{}{}",
                    entry.name,
                    w,
                    h,
                    if hit { "  cached" } else { "" }
                );
            }
            Err(reason) => {
                missing += 1;
                println!(
                    "none  {:<40} {reason}  [{}]",
                    entry.name,
                    entry.parsing_name()
                );
            }
        }
    }
    println!("\n{ok} icons ({cached} cached), {missing} missing");
}

fn run_dock(args: &[String], after_update: Option<&str>) {
    // One instance per session; a second launch brings the running dock forward.
    let guard = match single::acquire() {
        single::Acquired::Primary(guard) => guard,
        single::Acquired::Secondary(signal) => {
            signal.raise();
            return;
        }
    };

    // Said in the log, so that a start nobody saw can be told from one that never happened.
    rostod_windows::log::note("starting", &args.join(" "));

    // A sign-in entry left by another copy — an install that moved, or a
    // development build, whose console would open at every login — is cleared.
    startup::forget_stale();

    // Started again by the helper after an update: say so if it did not go well, and clear away what earlier
    // updates left behind.
    if let Some(said) = after_update
        .and_then(|report| install::take_report(Path::new(report)))
        .and_then(|report| report.message())
    {
        notice::show(said);
    }
    std::thread::spawn(install::tidy);

    // So the window, the tray and the Start entry share one identity.
    taskbar::set_process_app_id();

    let dock = Dock::start();
    let handle = dock.handle();
    {
        let handle = handle.clone();
        guard.watch_activation_requests(move || handle.summon());
    }

    // The dock lives on its own thread; this one holds the tray icon until Quit.
    let quit = handle.clone();
    tray::run(move || handle.summon(), move || quit.close());
    drop(dock);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(args: &[&str]) -> Mode {
        Mode::of(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn the_command_line_says_what_to_do() {
        assert_eq!(mode(&[]), Mode::Dock { after_update: None });
        assert_eq!(mode(&["--startup"]), Mode::Dock { after_update: None });
        #[cfg(debug_assertions)]
        {
            assert_eq!(mode(&["--scan"]), Mode::Scan);
            assert_eq!(mode(&["--icons"]), Mode::Icons);
            assert_eq!(
                mode(&["--write-icon", "a.ico"]),
                Mode::WriteIcon("a.ico".into())
            );
            assert_eq!(
                mode(&["--write-icon"]),
                Mode::WriteIcon("rostod.ico".into())
            );
            // The tools come before the update's helper, as they always did.
            assert_eq!(mode(&["--install-update", "j", "--scan"]), Mode::Scan);
        }
        assert_eq!(
            mode(&["--install-update", "job.json"]),
            Mode::InstallUpdate(Some("job.json".into()))
        );
        // The helper is never a dock, even with no job to do.
        assert_eq!(mode(&["--install-update"]), Mode::InstallUpdate(None));
        assert_eq!(
            mode(&["--after-update", "report.json"]),
            Mode::Dock {
                after_update: Some("report.json".into())
            }
        );
        assert_eq!(mode(&["--after-update"]), Mode::Dock { after_update: None });
    }

    /// A release has no developer tools: their flags are only arguments, and the dock starts.
    #[cfg(not(debug_assertions))]
    #[test]
    fn a_release_ignores_the_developer_tools() {
        for flag in ["--scan", "--icons", "--write-icon"] {
            assert_eq!(mode(&[flag]), Mode::Dock { after_update: None });
        }
    }
}
