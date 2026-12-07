# Handoff

## The 0.3.0 console window (December 7, 2026)

Report: the MSI-installed Rostod opened a black console window on start, read at first as
the installer shipping a debug build.

What the evidence showed:

- `crates/rostod-app/src/main.rs` links as a console binary only under `debug_assertions`;
  release builds are GUI (`#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`).
- The 0.3.0 MSI's `rostod.exe` is byte-identical to the published portable release exe
  (SHA-256 `1e4dafaf…`) and carries PE subsystem 2 (GUI); debug builds carry subsystem 3.
- `RostodApp::new` called `taskbar::ensure_start_entry()` on every launch, and that writes a
  **per-user** Start entry pointing at the exe that is running. One `cargo run` therefore put
  "Rostod" in Start aimed at `target\debug\rostod.exe`, a console binary. Opening that entry
  gave the console window titled "Rostod", with the panel auto-hidden because Start had focus.

Fix: `taskbar::ensure_start_entry` returns early under `debug_assertions`, so a development
build never creates or repoints the Start entry. Installed and portable release builds are
unchanged, and an installed copy still deletes a stray per-user entry on start — verified by
planting one pointed at the debug exe and watching it disappear.

Left open:

- Debug builds still open a console. That is deliberate: `--scan` and `--icons` print.
- The release workflow does not assert the built exe's subsystem, so a console build could
  still reach an MSI without anyone noticing. A check after `tools/build-installer.ps1`
  would close that.
