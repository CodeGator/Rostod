# Roadmap

**The one place for features and future work.** If it is something Rostod could have, it is here
and nowhere else. Other documents describe how things work or why they
were built that way; they hold no plans. **Everything not ticked is an idea.** Nothing
on this list has been decided on, for or against: being listed does not mean a thing is agreed or planned,
and it may never be built. Ask first (see HANDOFF.md). When something is built, take it off this list; what is left
of it stays as its own item.

Suggested first two: pages by hotkey, and the icon size and magnification settings.

## Running apps

- [x] A dot under each docked app that has a window open, and a click that brings that window forward
  (a minimised one is restored; clicking again goes round an app's windows) instead of starting a second
  copy (`running.rs`, `dockpaint::draw_running`). Checked every 2 seconds. Not yet seen in the app: where
  the dot sits against the page name, and which apps match.
  - [ ] Apps whose shortcut starts a launcher (Steam games, an app that runs `launcher.exe`) show no dot
    and always start again. Could match on the window's own AppUserModelID or the shortcut's.
  - [ ] Apps on other virtual desktops, and apps that live only in the tray, count as not running.
- [ ] Keep in dock: pin a running app that is not docked yet, from a menu on its window.
- [ ] Jump list on an app's right-click menu: recent files, run as administrator, open file location,
  new window.
- [ ] Badges and progress on an icon: an unread count, download progress.

## Pages and apps

- [x] Back to the first page after a minute with the dock left alone on another: a switch in Preferences
  (`returnhome=` in the dock file, on by default; `RETURN_HOME_SECS` in `dock.rs`). Not yet seen in the app.
  - [ ] Choose the delay (30 s, 1 min, 5 min, never) instead of a fixed minute.
  - [ ] A page marked "sticky" that never returns.
- [ ] Jump to a page by hotkey (Ctrl+Alt+1..9), and cycle pages with the wheel over the launcher button.
- [ ] Switch page by context: a "Work" page in work hours, or when a given monitor is connected.
- [ ] Folders or stacks: one icon that opens a small grid, for pages that now scroll.
- [ ] Separators and spacers between groups of icons.
- [ ] Search from the launcher: type to filter every installed app, Enter to start it, "add to page".
- [ ] Per-page icon or colour, to tell pages apart at a glance.
- [ ] Recycle Bin, Downloads and Desktop stack items at the right end.
- [ ] Drag an app off the dock to remove it, and drag between pages.

## Look

- [ ] Icon size and magnification-strength settings (a slider like the width one).
- [ ] Light and dark glass tint, or an accent colour taken from the wallpaper.
- [ ] A custom icon per app (pick a `.ico` or PNG). It would also end stale shell icons for good: the
  icon cache is cleared for an app when it is added to the dock (built 26 December), but Windows' own
  cache can still hand back an old picture.

## Behaviour

- [ ] Apply "monitor under the pointer" only to the summon hotkey, keeping the dock fixed otherwise.
- [ ] Quiet hours: a hotkey or toggle that hides the dock until summoned, even with auto-hide off.

## Import, export and sharing

- [ ] Export and import the dock layout. The file is plain text, so a Back up / Restore button is cheap.
