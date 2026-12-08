#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod app;
mod menu;
mod prefs;
mod tabs;

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use rostod_core::{apps, settings};
use rostod_windows::{icon, icons, paths, single, startup, taskbar, theme};

fn main() -> eframe::Result<()> {
    let index = apps::build_index();

    // `rostod.exe --scan` prints the discovered app index and exits.
    if std::env::args().any(|a| a == "--scan") {
        let theme = theme::Theme::load();
        println!(
            "theme:   {} (accent #{:02X}{:02X}{:02X})",
            if theme.dark { "dark" } else { "light" },
            theme.accent.r(),
            theme.accent.g(),
            theme.accent.b()
        );
        for entry in &index {
            println!(
                "{:<40} {:<10} {}",
                entry.name,
                entry.category().label(),
                entry.target_label()
            );
        }
        println!("\n{} apps indexed", index.len());
        return Ok(());
    }

    // `rostod.exe --icons` reports which apps yield a real icon, and how many
    // came from the disk cache.
    if std::env::args().any(|a| a == "--icons") {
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
        return Ok(());
    }

    // One instance per session; a second launch raises the running one.
    let _guard = match single::acquire() {
        single::Acquired::Primary(guard) => guard,
        single::Acquired::Secondary => {
            single::ask_existing_to_toggle();
            return Ok(());
        }
    };

    // A sign-in entry left by another copy — an install that moved, or a
    // development build, whose console would open at every login — is cleared.
    startup::forget_stale();

    // Started by the sign-in entry: wait in the tray rather than showing.
    let start_hidden = std::env::args().any(|arg| arg == startup::STARTUP_ARG);

    // The shell owns where user data lives, so the settings files follow it:
    // preferences roam, while placement and backups stay on this PC.
    if let Some(dir) = paths::roaming_dir() {
        let local = paths::local_dir().unwrap_or_else(|| dir.clone());
        settings::init(dir, local);
    }
    // The panel reopens at the size it was last left, so the window is created
    // at that size rather than resized up to it on its first frame.
    let (settings, settings_note) = match settings::load() {
        settings::Loaded::Read(settings) => (settings, None),
        settings::Loaded::Missing => (settings::Settings::default(), None),
        // The profile is left exactly where it is: the panel starts fresh and
        // says why rather than letting an empty window look like lost data.
        settings::Loaded::Unreadable(reason) => (
            settings::Settings::default(),
            Some(format!(
                "Rostod could not read your saved settings ({reason}). The file was left \
                 untouched; changes made now are kept in settings.new beside it."
            )),
        ),
    };
    let size = app::initial_size(&settings);

    let show_requested = Arc::new(AtomicBool::new(false));
    // Must run before eframe creates the window, so the window and Start
    // entry share one AppUserModelID and Windows can match them when pinning.
    taskbar::set_process_app_id();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rostod")
            .with_inner_size([size.0, size.1])
            // Resizable, but never smaller than the layout reads at or larger
            // than a launcher has any business being.
            .with_min_inner_size([app::MIN_W, app::MIN_H])
            .with_max_inner_size([app::MAX_W, app::MAX_H])
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(true)
            .with_taskbar(false)
            .with_always_on_top()
            .with_icon(Arc::new(egui::IconData {
                rgba: icon::rgba(),
                width: 32,
                height: 32,
            })),
        ..Default::default()
    };

    eframe::run_native(
        "Rostod",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::RostodApp::new(
                cc,
                index,
                settings,
                settings_note,
                show_requested,
                start_hidden,
            )))
        }),
    )
}
