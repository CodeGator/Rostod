# Handoff

## Test fixtures in the real settings (December 7, 2026)

Report: the panel showed `Dev`, `Dev 2`, `Games` and `Media` tabs the user had never created, and
they kept coming back after being deleted.

What the evidence showed:

- Tabs live in `%APPDATA%\Rostod\settings`, as `tab=` lines, and every build — debug, portable and
  MSI — reads that one file.
- `crates/rostod-app/src/tabs.rs` tests call `settings::save`, and a test process never calls
  `settings::init`, so `settings_file()`'s `%APPDATA%` fallback aimed those saves at the real
  profile. One `cargo test --workspace` wrote ten times in a second (`settings.log`), the last
  leaving `dev` and `Dev 2`. Those saves also wrote `pins_imported=0` with no pins, so the next
  launch took the profile for a fresh one and re-imported the Start pins over the user's own list.
- A development build and an installed copy shared that file, so trying a change meant saving the
  real settings aside first.

Fix: `settings::save` writes nothing unless `init` has named the folder, so a process that was
never told where user data lives — every test binary — cannot overwrite a profile. A debug build
now reads and writes `Rostod\dev`, so a development copy has a profile to itself.

Left open:

- `settings.before-autoimport`, `settings.watch.log` and `view` in the roaming folder come from an
  earlier instrumented build; nothing in this tree writes them and they can be deleted.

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
