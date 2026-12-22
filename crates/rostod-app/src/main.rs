#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rostod_core::apps;
use rostod_windows::dockwin::Dock;
use rostod_windows::{icon, icons, single, startup, taskbar, tray};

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

    // One instance per session; a second launch brings the running dock forward.
    let _guard = match single::acquire() {
        single::Acquired::Primary(guard) => guard,
        single::Acquired::Secondary => {
            single::ask_existing_to_toggle();
            return;
        }
    };

    // A sign-in entry left by another copy — an install that moved, or a
    // development build, whose console would open at every login — is cleared.
    startup::forget_stale();

    // So the window, the tray and the Start entry share one identity.
    taskbar::set_process_app_id();

    let dock = Dock::start();
    let handle = dock.handle();
    {
        let handle = handle.clone();
        single::watch_activation_requests(move || handle.summon());
    }

    // The dock lives on its own thread; this one holds the tray icon until Quit.
    let quit = handle.clone();
    tray::run(move || handle.summon(), move || quit.close());
    drop(dock);
}
