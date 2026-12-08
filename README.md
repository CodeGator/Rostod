# Rostod

Rostod is a keyboard-first Start menu replacement for Windows 11, written in Rust with egui. It
keeps the system look — Segoe UI, your accent colour and real shell icons — and adds named tabs, so
the apps for one kind of work can sit together without cluttering Start.

<p align="center">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-fad21e?style=flat-square&labelColor=16222c"></a>
  <a href="https://github.com/CodeGator/Rostod/issues"><img alt="Report an issue" src="https://img.shields.io/badge/issues-report%20one-fad21e?style=flat-square&labelColor=16222c&logo=github&logoColor=white"></a>
  <br>
  <img alt="Runs on Windows 11" src="https://img.shields.io/badge/runs%20on-Windows%2011-fad21e?style=flat-square&labelColor=16222c">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-fad21e?style=flat-square&labelColor=16222c&logo=rust&logoColor=white">
  <img alt="Built with egui" src="https://img.shields.io/badge/built%20with-egui-fad21e?style=flat-square&labelColor=16222c">
</p>

<p align="center">
  <a href="#development"><img alt="Build from source" height="40" src="https://img.shields.io/badge/Build%20from%20source-16222c?style=for-the-badge"></a>
</p>

## Features

- **Find apps fast** with fuzzy search over Start Menu shortcuts and Store apps, including real
  shell icons rather than generic tiles.
- **Browse the way you think** with Category, Grid and List views, a letter rail and a pinned grid
  for the apps you use most.
- **Pin what you use**, group pins into folders, and reorder them by dragging.
- **Work in tabs**: the Start page remains the first tab, and named tabs hold the apps for a project
  or task. An app can
  appear in more than one tab, and tabs can be filled from the right-click menu, an in-panel picker
  or by dragging from Start.
- **Act on any app** from its context menu: run as administrator, open its file location, open app
  settings, uninstall it, take it out of Rostod (restorable from Preferences), or add it to a tab.
- **Make it yours** with Windows light/dark mode, an accent override, a configurable summon
  shortcut, start-at-login and a choice of monitor and edge.
- **Open it with the mouse**: a docked panel leaves a small handle on its edge while the panel is
  closed. It can wait for the pointer to come near (the default), stay on screen, or be off.
- **Stay current**: the app list refreshes as shortcuts change, Windows pins are imported once, and
  a second launch raises the running panel instead of starting another copy.

## Requirements

Windows 11 (x64) and a stable Rust toolchain. The release profile enables LTO and strips symbols.
The installer additionally needs the [WiX Toolset](https://wixtoolset.org/) 4 or later
(`dotnet tool install --global wix`).

## Development

The Rust code is a workspace:

| Crate | Purpose |
|---|---|
| `rostod-core` | App discovery and index, settings and menu layout |
| `rostod-windows` | Shell icons, monitors, startup, single instance, hotkey, tray, theme and taskbar pinning |
| `rostod-app` | The egui/eframe application and the `rostod` binary |

Build the release binary and run it:

```console
cargo build --release -p rostod-app
cargo run --release -p rostod-app
```

A build that came out of a `target` folder — a debug build, a release build started with `cargo`,
or a test — keeps its own data folder (`%APPDATA%\Rostod\dev`, and its caches under
`%LOCALAPPDATA%\Rostod\dev`), so working on Rostod never reads or rewrites the settings of the copy
the user runs. Only a process that has been told where user data lives can save settings at all, so
running the test suite cannot overwrite a profile either.

Build the Windows installer (output: `target\installer\Rostod-<version>-x64.msi`):

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1
```

The MSI installs Rostod to Program Files for all users, adds an all-users Start shortcut carrying
Rostod's AppUserModelID, and registers the app in Windows' installed-apps list for clean upgrades
and removal. The profile is deliberately not part of the package, so installing, upgrading,
repairing or removing Rostod never touches the user's tabs and pins. The release workflow builds
the MSI, a portable ZIP and `SHA256SUMS.txt`.

Before opening a pull request, please make sure the checks pass:

```console
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

Preferences, tabs, pins and hidden apps are stored as `key=value` lines in
`%APPDATA%\Rostod\settings`, so they follow a roamed profile. What only means something on this
PC stays in `%LOCALAPPDATA%\Rostod`: window placement in `placement`, the icon cache in `icons`,
and the backups of the settings file. Delete the roamed `settings` file to reset the app. Before
each write Rostod keeps the profile it replaces as `settings.bak`, and the profile from before a
version's first write as `settings.<version>.bak`, so an upgrade or a bad write can always be
undone by copying one back. A profile that cannot be read is left untouched and new lines go to
`settings.new`, with the reason shown in Preferences. `rostod.exe --scan` prints the discovered
app index, `--icons` reports which apps yield a real icon, and `--startup` starts the app in the
tray without showing the panel.

## Feedback and contributing

The most useful help is to try Rostod with your own Start layout and report what goes wrong on the
[Issues page](https://github.com/CodeGator/Rostod/issues), with your Windows build and the steps to
reproduce it. Pull requests are welcome too; please run the checks above first.

## License

Copyright © 2026 CodeGator. Rostod is free software under the [MIT License](LICENSE), without any
warranty.
