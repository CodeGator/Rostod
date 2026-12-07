//! The right-click menu shared by every app tile and row.

use eframe::egui;

use rostod_core::apps::{AppEntry, Target};
use rostod_core::settings::Tab;

/// A right-click menu choice that changes state or hands work to the shell.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum AppCommand {
    Pin(bool),
    MoveToFront,
    AddToTab(usize),
    RemoveFromTab,
    OpenLocation,
    RunAsAdmin,
    AppSettings,
    /// Take the app out of Rostod's list; its shortcut stays on this PC.
    RemoveFromStart,
    Uninstall,
}

/// The menu an app tile or row offers, in Start's order.
pub(crate) fn app_menu(
    ui: &mut egui::Ui,
    entry: &AppEntry,
    pinned: bool,
    in_pins: bool,
    can_remove: bool,
    tabs: &[Tab],
    in_tab: bool,
) -> Option<AppCommand> {
    let mut chosen = None;
    if in_pins && ui.button("Move to front").clicked() {
        chosen = Some(AppCommand::MoveToFront);
    }
    let label = if pinned {
        "Unpin from Start"
    } else {
        "Pin to Start"
    };
    if ui.button(label).clicked() {
        chosen = Some(AppCommand::Pin(!pinned));
    }
    if !tabs.is_empty() {
        ui.menu_button("Add to tab", |ui| {
            // The index, not the name: duplicate names can never add to the
            // wrong tab.
            for (index, tab) in tabs.iter().enumerate() {
                if ui.button(&tab.name).clicked() {
                    chosen = Some(AppCommand::AddToTab(index));
                    ui.close_menu();
                }
            }
        });
    }
    if in_tab && ui.button("Remove from tab").clicked() {
        chosen = Some(AppCommand::RemoveFromTab);
    }
    if matches!(entry.target, Target::Shortcut(_)) {
        ui.separator();
        if ui.button("Run as administrator").clicked() {
            chosen = Some(AppCommand::RunAsAdmin);
        }
        if ui.button("Open file location").clicked() {
            chosen = Some(AppCommand::OpenLocation);
        }
    }
    ui.separator();
    if ui.button("App settings").clicked() {
        chosen = Some(AppCommand::AppSettings);
    }
    if can_remove && ui.button("Uninstall").clicked() {
        chosen = Some(AppCommand::Uninstall);
    }
    // Always offered: an app whose shortcut outlived its files has no
    // uninstaller left, and this is the only way to get its tile out.
    if ui.button("Remove from Rostod").clicked() {
        chosen = Some(AppCommand::RemoveFromStart);
    }
    if chosen.is_some() {
        ui.close_menu();
    }
    chosen
}
