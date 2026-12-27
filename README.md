# Rostod

Rostod is a liquid-glass app dock for Windows 11, written in Rust. It sits on the top or bottom edge
of your screen, shows your apps as real shell icons over a glass lens that samples your wallpaper,
and groups them into named pages. It follows your Start menu, so there is nothing to set up.

<p align="center">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-fad21e?style=flat-square&labelColor=16222c"></a>
  <a href="https://github.com/CodeGator/Rostod/issues"><img alt="Report an issue" src="https://img.shields.io/badge/issues-report%20one-fad21e?style=flat-square&labelColor=16222c&logo=github&logoColor=white"></a>
  <br>
  <img alt="Runs on Windows 11" src="https://img.shields.io/badge/runs%20on-Windows%2011-fad21e?style=flat-square&labelColor=16222c">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-fad21e?style=flat-square&labelColor=16222c&logo=rust&logoColor=white">
</p>

<p align="center">
  <a href="#building"><img alt="Build from source" height="40" src="https://img.shields.io/badge/Build%20from%20source-16222c?style=for-the-badge"></a>
</p>

## Screenshots

<p align="center">
  <img alt="The dock, with the launcher, the menu button and seven apps" src="docs/images/dock.png">
</p>

<table>
  <tr>
    <td align="center"><img alt="The page menu" src="docs/images/pages.png"><br><sub>Pages</sub></td>
    <td align="center"><img alt="The dock's menu" src="docs/images/menu.png"><br><sub>The dock's menu</sub></td>
  </tr>
  <tr>
    <td align="center"><img alt="An app's menu" src="docs/images/app-menu.png"><br><sub>An app's menu</sub></td>
    <td align="center"><img alt="Preferences" src="docs/images/preferences.png"><br><sub>Preferences</sub></td>
  </tr>
  <tr>
    <td align="center"><img alt="The user guide" src="docs/images/user-guide.png"><br><sub>User guide</sub></td>
    <td align="center"><img alt="Check for updates" src="docs/images/check-for-updates.png"><br><sub>Check for updates</sub></td>
  </tr>
</table>

## Using the dock

- **Pages.** Apps live on named pages. The first page is always "Dock"; it can't be renamed or
  deleted. Open the page menu to switch pages, and add, rename or delete the others.
- **Apps.** The app list follows the Start menu. Its folders are watched, so a new install shows up
  within a couple of seconds, and Store apps are read again every few minutes. You can also drop a
  file or shortcut on the dock to add it, and apps you drop are kept.
- **A new dock isn't empty.** The first time Rostod runs, with no saved dock, it puts a few standard
  Windows apps on the first page (File Explorer, Edge, Notepad, Calculator, Paint, Snipping Tool,
  Settings, whichever are installed). It never adds them to a dock that has been saved before.
- **Rearrange.** Drag an icon left or right along the dock; a bar shows where it will land.
- **Drag off.** Pull an icon off the dock onto the desktop or a folder to make a shortcut. The icon
  stays on the dock.
- **Right-click an app** for Move to page, Copy to page and Remove from this page. Apps that come
  from a shortcut also offer Run as administrator and Open file location.
- **Summon it.** Press the summon shortcut (`ctrl+alt+space` by default), launch Rostod a second
  time, or click its tray icon. The dock comes out of hiding for 5 seconds and opens the page menu.
  If another program already holds the shortcut, Preferences says "Taken: pick another".
- **Updates.** Choose Check for updates… in the dock's menu. An installed Rostod can download the
  new installer (checked against the release's SHA-256), close, install it and start again; any other
  copy is offered the release's page. Nothing is asked of GitHub until you choose it.
- **User guide.** Open the dock's menu and choose User guide… for the guide built into the program.
  Keep it in step with the dock: it is `crates/rostod-windows/src/dockguide.rs`.
- **Tray.** Rostod lives in the tray for the whole session. Only one copy runs at a time.

### Preferences

Open Preferences from the dock's menu. Esc, or a click anywhere else, closes it.

| Setting | What it does |
|---|---|
| Maximum width | Caps how wide the dock grows |
| Top or bottom | Which screen edge the dock sits on |
| Hide when not in use | Slides the dock away until you summon it or bring the pointer to the edge |
| Keep windows clear | Reserves the dock's space so maximised windows stop short of it (only when not auto-hiding) |
| Start at sign-in | Starts Rostod when you sign in to Windows (installed and portable builds only) |
| Display | Which monitor the dock appears on |
| Summon shortcut | The key combination that brings the dock out |
| Refresh icons | Reads the app icons again |

## Requirements

Windows 11 (x64) and a stable Rust toolchain. The release profile enables LTO and strips symbols.
The installer additionally needs the [WiX Toolset](https://wixtoolset.org/) 4 or later
(`dotnet tool install --global wix`).

## Building

The Rust code is a workspace:

| Crate | Purpose |
|---|---|
| `rostod-core` | App discovery and index, and the dock's data and file format (`dock.rs`) |
| `rostod-windows` | The dock window, glass and painting, popups, shell icons, tray, hotkey, startup and single instance |
| `rostod-app` | The `rostod` binary: single instance, the dock and the tray's message loop |

The dock is a plain Win32 layered window on its own thread, painted by `dockpaint.rs` and shown with
`UpdateLayeredWindow`. The menus, rename box, Preferences and About are layered windows on the same
thread. The About box's Open Source list is built from `Cargo.lock` by `rostod-windows/build.rs`.

Build the release binary and run it:

```console
cargo build --release -p rostod-app
cargo run --release -p rostod-app
```

Command-line options, for developers: these are in debug builds only (`cargo run -p rostod-app -- <option>`); a
release build has none of them.

- `rostod.exe --scan` prints the discovered app index and exits.
- `rostod.exe --icons` reports which apps yield a real icon.
- `rostod.exe --write-icon <file>` writes the app icon. The icon is drawn in code at any size;
  `assets\rostod.ico` is made with `cargo run -p rostod-app -- --write-icon assets\rostod.ico`.

Build the Windows installer (output: `target\installer\Rostod-<version>-x64.msi`):

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1
```

The MSI installs Rostod to Program Files for all users, adds an all-users Start shortcut and
registers the app in Windows' installed-apps list for clean upgrades and removal. The profile is not
part of the package, so installing, upgrading, repairing or removing Rostod never touches your
pages and apps.

### Releasing

Pushing to the `release` branch runs `.github/workflows/release.yml`, which checks the dependencies, runs
the tests and builds the MSI and a portable ZIP, then creates or updates a draft GitHub release tagged `v<version>`. The
version is the one `rostod-app` carries (`version` in `[workspace.package]` in the root
`Cargo.toml`). Releases are Windows x64 only. The MSI is not
Authenticode-signed, but its checksum file is signed with a [minisign](https://jedisct1.github.io/minisign/) key, and an
installed Rostod updates only from a release signed with the key built into it (`updates/update-key.pub`).

To sign a drafted release, run `./tools/sign-release.ps1`; the first time, `./tools/sign-release.ps1 -Init` makes the
key (commit the public key it writes). The private key, `%USERPROFILE%\.minisign\rostod.key`, and its passphrase must be
backed up: a lost key cannot be replaced for copies already installed, which would then have to be reinstalled by hand.
Copies older than the first signed release do not check signatures.

### Checks

Before opening a pull request, make sure these pass:

```console
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
cargo deny check
```

`cargo deny` (install it with `cargo install cargo-deny`) reads `deny.toml`: it fails on a dependency with
a known vulnerability, a yanked release or a licence that is not on the list. The release workflow runs it
too, so a release is not built from a lock file it would reject.

## Your data

Pages, apps and preferences are stored in `%APPDATA%\CodeGator\Rostod\dock`, so they follow a roamed profile.
Delete that file to reset the dock. Rostod does not read the `settings` file of the old panel
versions; it is left on disk, unread.

When something fails that nobody is looking at, Rostod writes a line about it to
`%LOCALAPPDATA%\CodeGator\Rostod\rostod.log` (64 KB each; when one fills it becomes `rostod.log.1`, and so on up to `rostod.log.3`, the oldest being
deleted, so there are never more than four). A failure you
caused, such as an app that will not start or a save that did not happen, is also shown in a message box.

A build that came out of a `target` folder — a debug build, a release build started with `cargo`,
or a test — uses `%APPDATA%\CodeGator\Rostod\dev\dock` instead, so working on Rostod never touches the copy
you run. For the same reason, "Start at sign-in" does nothing from such a build.

## Acknowledgements

Rostod's liquid-glass dock is ported from [MacDock](https://github.com/GodrezJr2/MacDock) by Jayson
Christopher Lim (MIT licence). Its look, its magnification and animation rates, and the way it captures
the wallpaper behind the dock follow MacDock's. The licence text is in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md), which also ships with the installer and the portable
ZIP and is shown under About Rostod > LICENSE. The crates Rostod is built from are listed under About
Rostod > OPEN SOURCE.

## Feedback and contributing

The most useful help is to try Rostod with your own Start layout and report what goes wrong on the
[Issues page](https://github.com/CodeGator/Rostod/issues), with your Windows build and the steps to
reproduce it. Pull requests are welcome too; please run the checks above first.

## License

Copyright © 2026 CodeGator. Rostod is free software under the [MIT License](LICENSE), without any
warranty.
