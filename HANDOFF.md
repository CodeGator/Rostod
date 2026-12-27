# Handoff

## To do next

- **Rewrite README.md.** It still describes the egui panel (tabs, pins, themes, the handle, "built
  with egui", the `rostod-app` crate as "the egui/eframe application"). Describe the dock instead:
  what it is, the pages, the preferences, the summon shortcut, the tray, building and releasing.
- Features still to build are in one list, [docs/roadmap.md](docs/roadmap.md). Open items here are about the
  state of things, not features. A feature is added to the roadmap, not to another list.
- The entries below this one (December 7 and 8) are about the old panel. They are history; the
  panel, its settings file and everything in them are gone.

## The dock replaces the panel (December 22, 2026)

Rostod is now a liquid-glass dock and nothing else. The egui panel, its themes, accent colour,
pins, tabs, hidden apps, "Import from Start menu" and "Pin to taskbar" were removed on purpose.
Nothing is imported from the old `settings` file; it is left on disk, unread.

How it is built:

- `rostod-windows/src/dockwin/` is the dock: a plain Win32 layered window on its own thread,
  painted by `dockpaint.rs` (pure, tested) and shown with `UpdateLayeredWindow`. The glass
  (`glass.rs`, a port of MacDock's lens) samples the wallpaper (`wallpaper.rs`). `text.rs` draws
  text with GDI.
  `dockwin/mod.rs` holds the window, its state and its message handling; beside it are `handle.rs` (the shared list
  and the `Handle` other threads use), `store.rs` (the dock file on disk), `sources.rs` (keeping the app list
  current), `menus.rs`, `motion.rs` (scrolling, animation, auto-hide), `drag.rs` (reordering by dragging along the row, and
  the OLE drag off the dock via `SHDoDragDrop`; not yet tested by hand), `appbar.rs`, `shortcut.rs` and `present.rs`.
- The popups are layered windows on the same thread, with glass from `dockmenu::glass_panel`:
  `dockmenu` (menus), `dockinput` (rename box), `dockprefs` (preferences), `dockabout` (About), `dockupdate` (Check for updates, which draws what `updates/` does), `dockguide` (the user guide, modelled on Dunbrec's; its text is a
  const in the file and is to be kept in step with the dock, and a test checks it names every menu entry and setting).
  They close when anything else is activated or the dock is clicked.
- `rostod-windows/src/updates/` is updating, taken from Dunbrec: `mod.rs` (asking GitHub for the latest release; the
  `Check` that `dockupdate` shows), `download.rs` (the installer, checked against `SHA256SUMS.txt`, over HTTPS from this
  repository's releases only), `install.rs` (the helper: a copy of `rostod.exe` run as `--install-update <job>` from the
  temporary files, which waits for Rostod to close, runs `msiexec /passive`, and starts Rostod with `--after-update
  <report>`), and `http.rs` (a small client over WinHTTP, so no TLS library is added). Only a copy the MSI installed
  (it writes `HKLM\Software\CodeGator\Rostod\InstallFolder`) offers Update now. The live tests are `#[ignore]`: run
  `cargo test -p rostod-windows -- --ignored` to ask the real GitHub. Not yet tried end to end: the update from one
  installed version to the next.
- `rostod-core/src/dock.rs` is the data and the file format (`%APPDATA%\CodeGator\Rostod\dock`, or
  `...\Rostod\dev\dock` for a build run from `target`): pages, apps, and the preferences. The
  first page is always "Dock" and cannot be renamed or deleted.
- `rostod-app` is now only `main.rs`: single instance, the dock, and the tray's message loop
  (`tray::run`). `rostod.exe --scan`, `--icons` and `--write-icon <file>` still work in debug builds (a release has no developer tools).
- `rostod-windows/build.rs` builds the Open Source list for About from `Cargo.lock`.

Behaviour worth knowing:

- Preferences: maximum width, top or bottom, hide when not in use, keep windows clear (an AppBar
  reservation, only when not auto-hiding), start at sign-in, display, summon shortcut, and
  Refresh icons. No Done button: Esc or clicking elsewhere closes it.
- The summon shortcut (default `ctrl+alt+space`) is registered on the dock's thread. If another
  program holds it, the preferences box says "Taken: pick another". On the author's machine
  another program holds the default.
- Summon (shortcut, second launch, tray click) brings the dock out of hiding for 5 seconds and
  opens the page menu.
- The app list follows the Start menu: the Start menu's folders are watched
  (`watch.rs`, `ReadDirectoryChangesW`), and the shortcuts are read again 1.5 seconds after the last change and
  checked once a minute in case a change was missed; Store apps are read again every 5 minutes (they have no
  folder to watch). Apps dropped on the dock are kept.
- Right-clicking an app: Move to page, Copy to page, Remove from this page, and for shortcut
  apps Run as administrator and Open file location.
- Start at sign-in does nothing from a development build, by the old rule (a `target` build must
  not reach the Run key).

Not checked by hand yet: Move/Copy to page, real file drops, mouse-wheel scrolling, the bottom
edge with auto-hide or reserved space, and a display other than the primary one (there is only
one on the author's machine).

The icon (`icon.rs`) is drawn in code at any size. `assets/rostod.ico` is made from it with
`cargo run -p rostod-app -- --write-icon assets\rostod.ico`. The exe itself has no icon embedded, so Explorer
shows a generic one for `rostod.exe`; the tray, installer and shortcuts use the new one.

## The console window at sign-in (December 8, 2026)

Report: after signing in to Windows, Rostod left an open console window on the desktop.

What the evidence showed:

- The console belongs to Rostod's own process, not to anything it starts: a release build is
  GUI-subsystem (the 0.3.0 check), so only a debug build carries a console, and the tray keeps the
  process — and its console — alive for the whole session.
- `startup::set` wrote the **running** executable into the per-user Run key whenever "Launch at
  sign-in" was ticked, from any build. One development run (`target\debug\rostod.exe`) therefore
  put a console binary at sign-in, and Windows started it at every login.
- Nothing removed that entry: `startup::current()` compared it with the installed exe, found the
  two different, and reported false, so Preferences showed the setting unticked and gave the user
  no way to clear the entry that was already there.

Fix:

- `startup::set` refuses to write the Run key from a build that came out of a `target` folder and
  says why in Preferences, so a development run cannot put a console binary at sign-in.
- `startup::forget_stale`, called once at startup, deletes an entry naming another executable, so
  the installed or portable copy clears a leftover development entry on its next run. Development
  builds leave the key alone, exactly as they never write it.

## A handle that opens the panel (December 8, 2026)

The panel could only be opened by the summon shortcut or the tray icon, both invisible. A docked
panel now leaves a handle on its docked edge, and a click on it opens the panel:

- `monitors::handle_place` puts a 10x46 point nub two points outside the panel's docked edge,
  centred on it, in the same logical points the panel is placed in. A floating (`center`) panel has
  no edge to hang one from, so it has none.
- The handle is its own window (`RostodApp::sync_handle`), because the panel's own window is
  `Visible(false)` while it is hidden and cannot draw anything then. It is frameless, transparent,
  always on top, out of the taskbar and never active, and it is shown only while the panel is off
  screen.
- Its own frame owns the slide animation (`draw_handle`): the nub grows out of the panel's edge
  over about 110 ms while the pointer is over the window, and tucks away when the pointer leaves.
  A click sets `show_requested` and calls `single::raise_primary_window`, the path the hotkey takes.
- Retraction asks for the pointer directly (`monitors::cursor_pos`) instead of trusting a
  pointer-leave event, and re-checks every 80 ms while the nub is out: a window that is never
  focused can go without that event, and then the nub stayed out after the pointer had left.
- `handle=off|hover|always` is a roamed preference, defaulting to `hover`: nothing sits on the
  desktop until the pointer comes near. Preferences -> Placement -> Handle sets it.

Left open: in `hover` the invisible nub window (16x52 points) is still there and swallows clicks
on that spot — a click there opens the panel rather than reaching the app underneath. `always`
keeps the nub on screen instead, and `off` removes the window altogether.

## Roaming and local data split (December 8, 2026)

`anchor=`, `monitor=` and `size=` only mean something on the machine that wrote them, and the
backups are recovery data for that same machine, so both moved out of the roamed profile:

- `%APPDATA%\CodeGator\Rostod\settings` — preferences, tabs, pins, hidden apps.
- `%LOCALAPPDATA%\CodeGator\Rostod\placement` — where the panel sits and which display it opens on.
- `%LOCALAPPDATA%\CodeGator\Rostod\settings.bak` and `settings.<version>.bak` — the backup copies.
- `%LOCALAPPDATA%\CodeGator\Rostod\icons` — the icon cache, as before.

A profile written before the split still carries its placement lines. `parse` applies them, and
the next save writes them to the local file and drops them from the roamed one, so nothing has to
be migrated by hand or deleted.

## Tabs and pins lost on a new release (December 8, 2026)

Report: every release ended with the saved tabs and pins gone, and rebuilding them.

What the evidence showed:

- Only the installer had ever been cleared of user data: the MSI owns Program Files and the
  all-users Start shortcut, never `%APPDATA%\Rostod`, so an upgrade could not delete the profile.
  The loss came from something that wrote the profile, and the write had no safety net: one save
  replaced the only copy.
- A development profile was chosen by `cfg!(debug_assertions)` alone, so a release build run from
  `target\release` (`cargo run --release`, or the exe the installer is made from) read and rewrote
  the installed copy's profile, as did the portable build.
- `load()` returned `None` for any read error and `main` fell back to `Settings::default()`, so a
  profile Windows refused to hand over was replaced by an empty one on the next save.

Fix:

- A build run from a `target` folder keeps `Rostod\dev` (crates/rostod-windows/src/paths.rs), so
  no debug, release-from-target, `--scan`, `--icons` or test run can see the installed profile.
  The installed and portable copies keep the profile the user has.
- `settings::save` copies the profile it is about to replace to `settings.bak`, and the profile
  from before this version's first write to `settings.<version>.bak`. Neither is ever removed.
- A profile that exists but cannot be read is reported as `Loaded::Unreadable`, never as a fresh
  one: the file is left alone, new lines go to `settings.new`, and Preferences says why.

Left open:

- `settings.before-autoimport`, `settings.watch.log` and `view` in the roaming folder come from an
  earlier instrumented build; nothing in this tree writes them and they can be deleted.

## Test fixtures in the real settings (December 7, 2026)

Report: the panel showed `Dev`, `Dev 2`, `Games` and `Media` tabs the user had never created, and
they kept coming back after being deleted.

What the evidence showed:

- Tabs live in `%APPDATA%\CodeGator\Rostod\settings`, as `tab=` lines, and every build — debug, portable and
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
