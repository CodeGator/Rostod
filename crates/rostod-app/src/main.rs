#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rostod_core::apps;
use rostod_windows::dockwin::Dock;
use rostod_windows::updates::install::{self, AFTER, INSTALL};
use rostod_windows::{icon, icons, notice, single, startup, taskbar, tray};

fn main() {
    // `rostod.exe --scan` prints the discovered app index and exits.
    if std::env::args().any(|a| a == "--scan") {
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
        return;
    }

    // `rostod.exe --write-icon <file>` writes the app's icon file (assets/rostod.ico) and exits.
    if let Some(at) = std::env::args().position(|a| a == "--write-icon") {
        let path = std::env::args()
            .nth(at + 1)
            .unwrap_or_else(|| "rostod.ico".into());
        match icon::write_ico(std::path::Path::new(&path)) {
            Ok(()) => println!("wrote {path}"),
            Err(err) => eprintln!("could not write {path}: {err}"),
        }
        return;
    }

    // `rostod.exe --icons` reports which apps yield a real icon, and how many
    // came from the disk cache.
    if std::env::args().any(|a| a == "--icons") {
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
        return;
    }

    // `rostod.exe --install-update <job>` is the update's helper: a copy of this program, run from the temporary
    // files, that waits for Rostod to close, installs the new version and starts it. It is never a dock.
    if let Some(at) = std::env::args().position(|a| a == INSTALL) {
        if let Some(job) = std::env::args().nth(at + 1) {
            install::run_helper(std::path::Path::new(&job));
        }
        return;
    }

    // One instance per session; a second launch brings the running dock forward.
    let guard = match single::acquire() {
        single::Acquired::Primary(guard) => guard,
        single::Acquired::Secondary(signal) => {
            signal.raise();
            return;
        }
    };

    // Said in the log, so that a start nobody saw can be told from one that never happened.
    rostod_windows::log::note(
        "starting",
        &std::env::args().skip(1).collect::<Vec<_>>().join(" "),
    );

    // A sign-in entry left by another copy — an install that moved, or a
    // development build, whose console would open at every login — is cleared.
    startup::forget_stale();

    // Started again by the helper after an update: say so if it did not go well, and clear away what earlier
    // updates left behind.
    if let Some(at) = std::env::args().position(|a| a == AFTER) {
        let said = std::env::args()
            .nth(at + 1)
            .and_then(|report| install::take_report(std::path::Path::new(&report)))
            .and_then(|report| report.message());
        if let Some(said) = said {
            notice::show(said);
        }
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
