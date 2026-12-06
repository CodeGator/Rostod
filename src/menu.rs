//! The right-click menu shared by every app tile and row.

use eframe::egui;

use crate::apps::{AppEntry, Target};

/// A right-click menu choice that changes state or hands work to the shell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AppCommand {
    Pin(bool),
    MoveToFront,
    OpenLocation,
    RunAsAdmin,
    AppSettings,
    Uninstall,
}

/// The menu an app tile or row offers, in Start's order.
pub(crate) fn app_menu(
    ui: &mut egui::Ui,
    entry: &AppEntry,
    pinned: bool,
    in_pins: bool,
    can_remove: bool,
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
    if chosen.is_some() {
        ui.close_menu();
    }
    chosen
}
