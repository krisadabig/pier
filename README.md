# Pier

A floating button for Windows that opens a **pie menu**, like AssistiveTouch on iPhone.
Written in Rust against the plain Win32 API: one small exe, a few MB of memory, no browser engine.
Thumbnails for the Downloads fan are made by a short-lived helper (`pier.exe --thumbs`), so Windows'
thumbnail add-ons never stay loaded in Pier.

Pier leaves the Windows taskbar alone, so maximized and full-screen windows behave as usual.

## Using it

- **Press, flick, release.** Press the button, move toward an item, let go. Direction is what counts, so a
  short flick is enough. Let go in the middle to cancel.
- **Or click, then click.** Click the button; the pie stays open. Click an item, or click the middle,
  click outside or press `Esc` to close it.
- **Move it.** Drag the button anywhere. It glides to the nearest side of the screen and remembers its spot.
- It **fades** when you're not using it and **hides** while a full-screen app (game, video) is in front.
- **Right-click** the button for Settings…, Start with Windows, Hide for 1 hour, and Quit Pier. An orange
  dot on the button means an update is ready; the right-click menu then offers to install it.

### What's in the pie

| Item | What it does |
|---|---|
| **Apps** | Opens the app, or switches to it if it's open (a dot shows it's open). Choosing an app that's already in front minimizes it; with several windows, it cycles through them. |
| **Downloads** | Your newest files stack up beside the button in a right-aligned column: newest at the bottom, just above an **Open in Arke** row that shows your file manager's icon. Each shows a thumbnail with a type badge, then size and age. Click to open, drag a file out into another app, or right-click to show in folder or move to the Recycle Bin. |
| **Recycle Bin** | Opens the Recycle Bin. Its icon shows empty or full. |
| **Start** | Opens the Start menu. |
| **Submenus** | Open a second pie in place; the middle becomes a back arrow. |

The pie holds up to 6 items per level; any more go into a **More** slice automatically.

## Install

1. Download `PierSetup.exe` from the [latest release](https://github.com/krisadabig/pier/releases/latest) and run it.
   It installs just for you, in `%LOCALAPPDATA%\Programs\Pier`, so Windows won't ask for administrator rights.
   You can choose a Start menu shortcut and whether Pier starts with Windows.
2. On first run the menu gets Start, Downloads, Recycle Bin and the apps pinned to your taskbar.
3. To remove Pier: **Settings → Apps → Installed apps → Pier → Uninstall**. It asks whether to keep your settings.

Windows SmartScreen may warn the first time, because the installer isn't code-signed with a paid certificate.
Choose **More info → Run anyway**. Updates are signed (see Releases) and checked before they're installed.

Prefer no installer? Take `pier.exe` from the release and put it anywhere; it runs the same.

- `pier.exe --quit` closes Pier.
- Running `pier.exe` again while it's hidden shows the button.

## Settings

Right-click the button → **Settings…** (or run `pier.exe` again). Four pages:

- **General**: start with Windows, button size, how faded it gets and when, hold time, side, full-screen
  hiding, running dots.
- **Menu**: a live preview of the pie, and the items in order. Add apps from the Start menu list, browse
  for a file or folder, or drag files onto the window. Drag to reorder or into a group; rename, change
  arguments and icons.
- **Downloads**: folder, how many files the fan shows, its icon, and the file manager.
- **About**: version, update check, the settings file, Restore defaults.

Changes save at once and the button follows. `Ctrl+Z` undoes, `Delete` removes the selected menu item.

Everything lives in `%APPDATA%\Pier\config.json`, which you can still edit by hand; Pier reloads it when
you save. If the file has a mistake, Settings opens and offers to use the last good settings.

```json
{
  "button": { "size": 48, "idle_opacity": 0.4, "fade_after": 3.0, "hold_ms": 250 },
  "check_updates": true,
  "hide_on_fullscreen": true,
  "running_dots": true,
  "file_manager": "C:\\Program Files\\Arke\\arke.exe",
  "downloads": { "path": null, "icon": null, "items": 10 },
  "menu": [
    { "action": "start" },
    { "action": "downloads" },
    { "action": "recycle_bin" },
    { "action": "open", "path": "C:\\path\\to\\Brave.lnk" },
    { "action": "open", "path": "C:\\Program Files\\Arke\\arke.exe", "name": "Arke", "icon": "C:\\icons\\arke.png" },
    { "action": "submenu", "name": "Games", "items": [
        { "action": "open", "path": "C:\\path\\to\\game.lnk" }
    ] }
  ]
}
```

| Setting | Meaning |
|---|---|
| `button.size` | Diameter at 100 % display scaling (24–128). |
| `button.idle_opacity` | How visible the button is when not in use (0.1–1.0). |
| `button.fade_after` | Seconds before it fades. |
| `button.hold_ms` | How long to hold before the pie opens (120–1000 ms). |
| `hide_on_fullscreen` | Hide while a full-screen app is in front. |
| `running_dots` | Show a dot next to apps that are open. |
| `check_updates` | Look for a new version on GitHub once a day. |
| `file_manager` | Program used to open folders (empty = Windows' default). |
| `downloads` | `path` (empty = your Downloads folder), custom `icon`, and how many `items` the fan shows (up to 12). |
| `menu` | The pie, in order. Every item has an `action` and may have a `name` and an `icon` (`.ico` or `.png`). |

Actions: `open` (`path`, optional `args`: an app, shortcut, file, folder or link), `start`, `downloads`,
`recycle_bin`, `submenu` (`items`).

Where the button sits is kept apart in `%APPDATA%\Pier\state.json`, so moving it never rewrites your
settings.

**Coming from the dock version?** Pier turns your pinned apps into menu items on first run, keeps a copy of
the old file as `config.dock-backup.json`, and puts the Windows taskbar back if the dock had hidden it.

## Build

Needs Rust (stable). Works with the MSVC toolchain or the GNU one:

```powershell
cargo build --release
cargo test
```

The exe lands in `target\release\pier.exe`.

Notes for the GNU toolchain (`stable-x86_64-pc-windows-gnu`):

- The `windows` crate is pinned to 0.58, the newest version that links through bundled import libraries.
  Later versions need `dlltool` plus an assembler, which the GNU toolchain doesn't ship.
- If the project sits in a very deep folder, point `CARGO_TARGET_DIR` at a short path.

### Releases

```powershell
.\scripts\release.ps1 -NewKey    # once: makes the signing key (you type its password)
.\scripts\release.ps1 -DryRun    # builds, stamps the icon, signs dist\pier.exe, makes dist\PierSetup.exe (needs NSIS: winget install NSIS.NSIS)
.\scripts\release.ps1            # also creates the GitHub release from CHANGELOG.md
cargo test -p pier published_release_verifies -- --ignored   # then: download and verify it like Pier does
```

The secret key is kept in `%USERPROFILE%\.minisign\pier.key`, outside the repo. Back it up: without it,
existing copies of Pier won't accept new updates. The app icon in `assets\pier.ico` is drawn from the real
button; after changing the button, run `cargo test -p pier write_app_icon -- --ignored`.

Set `PIER_LOG=1` before starting Pier to write a debug log to `%TEMP%\pier.log`.

## Known limits

- Primary monitor only.
- Gestures, a hotkey and a bar mode are planned. See [docs/PLAN.md](docs/PLAN.md).

## License

[AGPL-3.0](LICENSE). The libraries built into `pier.exe` and their licenses are listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) (regenerate with `.\scripts\notices.ps1`).
