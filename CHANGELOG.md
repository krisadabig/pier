# Changelog

## Unreleased

- **Portable.** Pier comes as a zip: extract the `Pier` folder anywhere and run it. Settings live in `data\`
  beside `pier.exe` (copied from `%APPDATA%\Pier` on first run). Settings → About → **Remove Pier from this PC**
  undoes everything outside the folder. The installer is gone: if you installed 0.1.0, uninstall it from
  Settings → Apps first and keep your settings.
- **Folders follow Windows.** Pier opens folders with the app Windows uses for folders: File Explorer, or the
  one you made the default (such as Arke). The File manager setting is gone; the Downloads fan's last row
  names that app and shows its icon.
- **Faster Settings.** The Add dialog opens and scrolls smoothly, and Settings uses less memory.
- **Fixed:** the last menu item's details covered the note under the list.
- **Fixed:** New group closed the Settings window.
- **Fixed:** choosing an app with three or more windows only flipped between the front two; it now cycles
  through all of them.
- **Fixed:** dragging a menu item right after Delete or Ctrl+Z could close Settings or move the wrong item.
- **Fixed:** the Size and Hold sliders didn't reach the full ranges the settings file allows.
- **Fixed:** an update could report success while the old version was still running; it now waits
  for the old Pier to exit and checks that the new one really started.
- **Changed:** Fade after goes up to 60 s (was 30 s on the slider); the settings file now uses the same
  1–60 s range (it allowed 0.5–600 s, which jumped when the slider was touched).
- **Fixed:** with Downloads pinned to the taskbar, the first-run menu showed Downloads twice.
- **Safer updates:** the signature now names the version, so an older signed Pier can't be
  installed as a newer one.

## 0.1.0

First release.

- **The button.** A small floating button that fades when idle. Press and flick, or click, to open a pie menu of
  your apps, folders, Start and Recycle Bin. Drag it anywhere; it hides while a full-screen app is in front.
- **Downloads.** Your newest files stack up beside the button with thumbnails. Click to open, drag a file
  into another app, or right-click to show it in its folder or move it to the Recycle Bin.
- **Settings window.** General, Menu, Downloads and About pages. Every change applies at once, and Ctrl+Z
  undoes. The menu editor adds apps from the Start menu, by browsing or by dragging files in; reorder, group,
  rename and pick icons, with a live preview of the pie.
- **File manager choice.** Folders open in File Explorer, Arke (when installed) or another app you pick.
- **Installer.** `PierSetup.exe` installs Pier just for you (no administrator prompt), with an optional Start
  menu shortcut and start with Windows. Uninstall from Settings → Apps; it asks whether to keep your settings.
- **Signed updates.** Pier can check GitHub once a day and installs a new version only after checking its
  signature.
