# Pier 2: floating button with a pie menu

Status: **Phase 1 and the Downloads fan built** (2026-12-11). Next: Phase 2, the settings and updates window.

### What changed while building Phase 1

- The button always snaps to a side, so the pie is always a **fan**; it turns up or down near the top or
  bottom of the screen so no slice falls off. (A full circle would only be needed for a free-floating button.)
- The hovered item's **name shows beside its slice**, on the side away from the button, not in the centre
  (the centre is only as big as the button).
- The button's position is saved in `state.json`, not `config.json`, so dragging never rewrites settings.
- Open questions settled: a quick drag moves the button, holding 250 ms opens the pie; the pie is centred on
  the button; open apps get a dot; the button is a plain translucent circle.
- Found while testing: opening the Downloads grid raised memory to about 60 MB, because Windows' thumbnail
  add-ons loaded into Pier and stayed. Fixed: thumbnails are now made by a short-lived helper process
  (`pier.exe --thumbs`), and Pier stays around 7 MB.

## Why the change

The dock version of Pier sat on top of the screen without Windows knowing about it. Maximized windows
went under it, and the real taskbar had to be hidden, taking the tray, `Win + 1…9`, jump lists and
progress bars with it. Matching all of that would mean rebuilding the whole taskbar.

Pier 2 stops competing with the taskbar. It becomes a small **floating button**, like AssistiveTouch on
iPhone. Press it, and a **pie menu** opens around it. The Windows taskbar goes back to normal.

## Decisions so far

| Topic | Decision |
|---|---|
| Dock | **Replaced.** Pier is only the floating button from now on. |
| Taskbar | **Left alone.** Pier no longer auto-hides it, and puts it back if an older Pier hid it. |
| Menu | **Pie menu.** Press, hold, move toward an item, release. A plain click also works. |
| Configurable | **Phase 2:** a settings window (egui) with instant saving; `config.json` stays the store. |
| File drop on the button | **Not in v1.** |
| Extra gestures (double-click, right-click, hotkey, middle-click) | **Wanted, planned for a later phase.** v1 keeps right-click for the Pier menu only. |

## The button

- A round, semi-transparent button, about 48 px at 100 % scaling, always on top.
- **Drag to move.** When released it **snaps to the nearest left or right edge**, staying fully visible.
  Its position is remembered.
- **Fades** to about 40 % opacity after 3 seconds without use; full opacity on hover.
- **Hides during full-screen apps** (games, videos, presentations) and comes back afterwards.
- A drag of fewer than ~6 px counts as a press, so small mouse jitter never moves the button by accident.

## The pie menu

### Opening and choosing

Two ways, both always work:

1. **Press, hold, move, release.** Press on the button; the pie opens. Without letting go, move toward an
   item (it highlights); release to run it. Release in the centre to cancel.
2. **Click, then click.** Click the button; the pie stays open. Click an item to run it, or click outside,
   press `Esc` or click the centre to close it.

Choosing goes by **direction, not distance**: once the pointer leaves a small dead zone in the centre, the
item in that direction is selected even if the pointer hasn't reached the icon. This is what makes pie
menus fast. Hovering an item shows its name in the centre of the pie.

### Shape

- **Full circle** when the button is away from the screen edges.
- **Half circle (fan)** opening toward the screen when the button is snapped to an edge, which is its usual
  place. The fan is centred on the button, so the press-and-drag motion feels the same everywhere.
- Up to **8 items** in a full circle and **6** in a fan. More items go into a **"More…"** slice that opens
  a second pie.

### Submenus

An item can open a **child pie** in place (for example "Apps" or "More…"). Inside a child pie, the
centre shows a back arrow; releasing or clicking there goes back one level.

### Items in v1

| Item | What it does |
|---|---|
| **Apps** (one per pinned app) | Opens the app, or switches to it if it's open. Pinned apps are copied from the taskbar on first run. |
| **Downloads** | Opens the Downloads grid we already built (newest files with thumbnails, Open in Arke). |
| **Recycle Bin** | Opens the Recycle Bin. Its icon shows empty or full. |
| **Start** | Opens the Start menu. |

The default menu on first run: Start, Downloads, Recycle Bin, and up to 5 pinned apps. Further pins go in
"More…".

## User journeys

### 1. First run

1. Start `pier.exe`.
2. If an older Pier had hidden the taskbar, Pier puts it back.
3. The button appears on the **right edge, at mid-height**.
4. A one-time hint bubble says: "Press and drag toward an item, or just click."
5. The menu already has Start, Downloads, Recycle Bin and the apps that were pinned to the taskbar.

### 2. Open an app (fast way)

1. Press and hold the button. The fan opens toward the screen.
2. Move the mouse toward Brave. Its slice highlights and "Brave" shows in the centre.
3. Release. Brave opens (or comes to the front), and the pie closes.

### 3. Get a recent download

1. Click the button, then click **Downloads** (or press, flick toward Downloads, release).
2. The Downloads grid opens next to the button.
3. Click a file to open it, right-click it for **Show in folder** or **Move to Recycle Bin**, or click
   **Open in Arke** for the whole folder.

### 4. Move the button out of the way

1. Drag the button anywhere. The pie doesn't open while dragging.
2. Release. It glides to the nearest edge and stays there next time.

### 5. Play a game or watch a video full screen

1. The game goes full screen; the button hides.
2. Leave full screen; the button comes back where it was.

### 6. Change the menu (v1)

1. Right-click the button → **Edit settings…** opens `config.json`.
2. Edit the items and save. Pier reloads by itself.

### 7. Leave and come back

- Right-click → **Hide for 1 hour**, **Start with Windows**, **Quit Pier**.
- `pier.exe --quit` from a script.

## Settings format

Every item is an **action**, so gestures, hotkeys and an in-app editor can reuse the same building blocks
later.

```json
{
  "button": { "size": 48, "idle_opacity": 0.4, "fade_after": 3.0 },
  "hide_on_fullscreen": true,
  "file_manager": "C:\\Program Files\\Arke\\arke.exe",
  "downloads": { "path": null, "icon": null, "items": 20 },
  "menu": [
    { "action": "start" },
    { "action": "downloads" },
    { "action": "recycle_bin" },
    { "action": "open", "path": "C:\\...\\Brave.lnk" },
    { "action": "open", "path": "C:\\Program Files\\Arke\\arke.exe", "name": "Arke", "icon": "C:\\icons\\arke.png" },
    { "action": "submenu", "name": "More", "items": [ { "action": "open", "path": "..." } ] }
  ],
  "gestures": {}
}
```

Actions in v1: `open`, `start`, `downloads`, `recycle_bin`, `submenu`.
Planned later: `screenshot`, `show_desktop`, `keys` (send a shortcut), `run` (a command), `pier_menu`.

## Phases

### Phase 1: the button and the pie (v1)

- Floating button: draw, drag, snap to edge, remember position, fade, hide in full screen.
- Pie menu: full circle and fan, press-drag-release and click-click, direction selection, highlight and
  name in the centre, submenus and "More…".
- Actions: `open` (with switch-to if running), `start`, `downloads`, `recycle_bin`, `submenu`.
- Right-click Pier menu: Edit settings, Reload, Start with Windows, Hide for 1 hour, Quit.
- Taskbar: never hidden; old auto-hide undone once.
- Config migration from the dock version (pinned apps become `open` items).

### Phase 1.5: Downloads as a Mac-style fan (built 2026-12-11)

- The Downloads grid became a fan: up to 12 files (10 by default) rise from the button in a gentle arc,
  oldest at the top, the newest just above an **Open in Arke** row at the bottom. Rows form one
  right-aligned column; the Arke row carries the file manager's own icon.
- Each row: thumbnail tile with a coloured type badge (ZIP, EXE, PDF, IMG...) and a label with the name,
  then size and age ("119 MB · 2h ago").
- Drag a file out of the fan into another app. Click to open; right-click to show in folder or recycle.

### Phase 2: the Pier window, for settings and updates (built 2026-12-11, not released yet)

Planned 2026-12-11. Today every setting means editing `config.json` by hand. Phase 2 gives Pier a real
window, and a way to update itself.

#### Decisions

| Topic | Decision |
|---|---|
| Built with | **Pier's own drawing** (tiny-skia + GDI, real Windows text boxes), not egui. egui did not link on the GNU toolchain, and lightweight is Pier's core value: the whole exe is about 1.2 MB and the open window uses about 10 MB. egui stays the fallback if this look falls short. |
| Process | The window runs as **`pier.exe --settings`**, its own short-lived process, like the thumbnail helper. The button process stays about 7 MB; the window's memory is freed when it closes. One exe to ship and update. |
| Saving | **Instant**, like Windows 11 Settings. Every change saves and the button updates live. Undo and Restore defaults cover mistakes. |
| Pages | **General, Menu, Downloads, About and updates**, all in Phase 2. |
| Updates | **GitHub Releases on a public repo.** Renamed from `pier-dock` to `pier` (Pier is no longer a dock) and made public on 2026-12-11. |
| Signing | Releases are signed with a minisign key (`scripts/release.ps1 -NewKey`); Pier refuses an update whose signature does not match the key built into it. The secret key stays outside the repo. |

#### How it fits together

- The settings process reads `config.json`, and writes it after every change (debounced about 300 ms,
  written to a temp file then renamed, so Pier never reads half a file).
- After each write it posts `WM_APP_RELOAD` to the running Pier, found by its window class. Pier reloads
  the way "Reload settings" does today. Hand edits keep working; Pier also reloads when the file changes.
- Only one settings window at a time: opening it again brings the existing one to the front.
- A live **preview** on the General and Menu pages draws the real button and pie with the same code
  Pier uses, so what you see is what you get.
- The window follows the monitor's scaling, uses Segoe UI, and opens centred on the screen with the button.
- The exe grows from about 1 MB to about 4 to 5 MB. Pier's memory at rest does not change.

#### Ways in

- Right-click the button → **Settings…** (replaces "Edit settings"; "Open config file" moves to About).
- Run `pier.exe` again (Start menu, desktop shortcut): shows the button if hidden, and opens Settings.
- When an update is ready: a small dot on the button, and "Update available" in the right-click menu.
- When `config.json` has an error: Pier opens Settings at the error instead of only a message box.

#### Pages

**General**
- Start with Windows.
- Button: size (32 to 72), idle opacity, fade after (seconds or never), side (left/right; dragging still works).
- Hide in full screen; running-app dots.
- Hold time before the pie opens (default 250 ms), for people who find it too quick or slow.
- Live button preview.

**Menu**
- A list of the pie's items with icon and name, beside a live pie preview that highlights the selected item.
- **Add:** pick from installed apps (Start menu list with search), browse for a file/folder/shortcut, or
  drag a shortcut, exe or folder into the window. Built-in actions (Start, Downloads, Recycle Bin) come
  from an "Add action" list.
- **Edit** the selected item: name, icon (from the app, a file, or reset), arguments.
- **Reorder** by dragging; **remove** with Delete or a button (with Undo).
- **Submenus:** "New group", then drag items into it; groups open as their own level in the list.
- Shows when a level has more than 6 items and a **More** slice will be added.

**Downloads**
- Folder (default: your Downloads), how many files (1 to 12), custom Downloads icon.
- File manager: Explorer or a chosen app (Arke), shown with its icon, as the fan's bottom row shows it.

**About and updates**
- Pier's version, and **What's new** for this version.
- **Check for updates** now; check automatically once a day (on by default, can be turned off).
- **Update now**: download, check, swap, restart (see below).
- **Restore defaults** (keeps a backup), **Open config file**, **Open logs folder**, link to the repo.

#### User journeys

1. **Make the button smaller.** Right-click → Settings… → General → drag Size. The real button shrinks as
   you drag. Close the window; nothing else to press.
2. **Add an app.** Settings → Menu → Add → Apps → type "spot" → Spotify. It appears in the list and the
   preview pie. Drag it to second place. Hold the real button: Spotify is there.
3. **Group games.** Menu → New group "Games" → drag Steam and two games in. The preview shows one Games
   slice; holding it opens the three.
4. **Undo a mistake.** Removed Brave by accident → Ctrl+Z or the "Removed Brave · Undo" bar.
5. **Change file manager.** Downloads → File manager → Arke. The fan's bottom row now says "Open in Arke".
6. **Update.** A dot appears on the button. Right-click → "Update available (0.3.0)" → About shows what's
   new → Update now → Pier restarts on 0.3.0 within a few seconds, at the same place.
7. **Broken hand edit.** A typo in `config.json` → Settings opens with a red bar naming the line, with
   "Open file" and "Use last good settings".

#### Updates in detail

- Source: the public repo's latest GitHub Release (`/repos/{owner}/{repo}/releases/latest`). No sign-in, no
  personal data sent; only Pier's version in the User-Agent.
- Each release attaches `pier.exe` and `pier.exe.sha256`. Pier downloads to `pier.new.exe` beside itself,
  checks the hash, then: quit the running Pier, rename `pier.exe` to `pier.old.exe`, rename the new one to
  `pier.exe`, start it. The new Pier deletes `pier.old.exe`. If the new one fails to start, the old one is
  put back.
- Release notes come from the release description, shown in What's new.
- Version in `Cargo.toml` is the single source; releases are tagged `v0.3.0` and so on.
- Releasing: a short script (`cargo build --release`, hash, `gh release create`), later a GitHub Action.
- Without code signing, Windows SmartScreen may warn on a freshly downloaded exe. In-app updates avoid
  most of that; signing can come later.

#### Going public (before 2d ships)

- (done 2026-12-11) Renamed `pier-dock` to `pier` (GitHub redirects the old URL) and made it public.
- Check history first: no personal paths, emails or tokens (commits already use the GitHub no-reply address).
- README gets screenshots of the pie, the fan and the settings window.

#### Milestones

- **2a** (done) The window: `--settings` process, a Pier-drawn shell with the four pages, General page, instant save and
  live reload, Settings… in the right-click menu.
- **2b** (done) Menu editor with preview, add from apps/browse/drag, reorder, groups, undo.
- **2c** (done) Downloads page, About page (version, restore defaults, open config), config error handling.
- **2d** (built; publishing waits) Update check, signed self-update with rollback, release script, exe icon.
  Still to do: make the signing key and publish the first release.

#### Open questions

- The update dot shows on the button and as "Update to X…" in the right-click menu (decided while building).
- Distribution: decided: portable only (a zip with a Pier folder, settings in data\). Tray icon or not?
- Light theme too, following Windows, or dark only (matches the pie)?

### Phase 3: gestures and hotkey

- Configurable double-click, middle-click and long-press actions.
- A global hotkey that opens the pie at the button (or at the mouse).
- New actions: `screenshot`, `show_desktop`, `keys`, `run`.

### Phase 4: in-app editing (folded into Phase 2)

- Edit mode: add, remove and reorder pie items without touching JSON (for example, drag an app from the
  desktop onto the open pie).
- Pick icons and names.

### Phase 4b: bar mode (idea, to firm up)

For people who'd rather not press and drag, and are fine with icons staying on screen.

- A setting picks the style: `"mode": "pie"` (default) or `"mode": "bar"`. Both use the **same `menu`
  list**, so switching never means setting things up twice.
- **Bar mode** shows the top-level items as a slim **vertical strip on the button's edge**, always visible,
  like a small version of the Pier v1 dock turned on its side. One click runs an item; submenus open as a
  small pie or a fly-out next to the strip.
- The strip can be dragged along its edge, fades when idle like the button, and hides during full-screen
  apps.
- Optional: **reserve its screen space** (register as a Windows "app bar"), so maximized windows stop
  beside it instead of under it. This fixes the problem the dock had, because the strip is small and sits
  on a side edge, away from the taskbar.
- Optional: **collapse to the button** after a few seconds, and expand again when hovered.
- Note: the pie already works without holding (click the button, then click an item), so bar mode is
  about seeing everything at a glance, not only about avoiding the drag.

### Phase 5: maybe

- Drop files on the button (show drop targets).
- Multiple monitors.
- Themes and light mode.

## What changes in the code

| Keep | Remove | New |
|---|---|---|
| Icon loading (`icons.rs`) | Dock layout, magnify, running-app section (`main.rs`) | `button.rs`: the floating button |
| Downloads grid (`stack.rs`) | Taskbar auto-hide (only the one-time restore stays) | `pie.rs`: drawing and choosing in the pie |
| Label drawing helpers (`label.rs`) | App-bar / dock positioning | `actions.rs`: what each item does |
| Window list (for switch-to and full-screen checks) | | New `config.rs` format and migration |
| Config file watch and reload | | |

## Questions still open

1. **Hold-to-drag-the-button vs. press-and-drag-to-choose.** Both start with pressing the button. Proposal:
   if the pointer moves more than ~6 px within the first 250 ms *and* the pie isn't open yet, it's a
   button drag; otherwise the pie opens and movement chooses. Alternative: drag the button only with a
   long press (500 ms), like iPhone. Which feels right?
2. **Where the pie opens.** Centred on the button (proposed), or centred on the mouse when the hotkey is used?
3. **Running apps.** Should an app item show a small dot when the app is open, as the dock did?
4. **Button look.** Plain translucent circle (like iPhone), or show an icon inside it?

## Done when (v1 checklist)

- [ ] Button appears, drags, snaps, fades and remembers its place.
- [ ] Press-drag-release and click-click both choose the right item in full and fan layouts.
- [ ] Every v1 action works; Downloads grid opens beside the button.
- [ ] Hides during full-screen apps and returns after.
- [ ] The Windows taskbar is never hidden; an old auto-hide is undone once.
- [ ] Settings reload on save; a broken file shows an error and keeps the last good menu.
- [ ] Stays under ~15 MB of memory and near 0 % CPU when idle.
