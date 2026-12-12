//! The General, Downloads and About pages, and the page shown when config.json can't be read.

use super::theme as t;
use super::ui::{F, R, Style, Ui, id};
use super::{Ask, Data, WM_APP_WORK};
use crate::config::{self, Edge};
use crate::update::{self, Release};
use crate::{system, util};
use std::sync::Mutex;
use tiny_skia::{Pixmap, PixmapPaint, Transform};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

// ----- General ------------------------------------------------------------------------------

pub fn general(ui: &mut Ui, d: &mut Data) {
    ui.title("General");
    ui.section("Startup");
    let mut a = d.autostart;
    if ui.toggle_row(id("autostart"), "Start with Windows", "Pier starts when you sign in.", &mut a) {
        system::set_autostart(a);
        d.autostart = system::autostart_enabled();
    }

    ui.section("Button");
    button_preview(ui, d);
    let b = &mut d.cfg.button;
    let mut size = b.size as f32;
    if ui.slider_row(id("size"), "Size", "", &mut size, 24.0, 128.0, 2.0, &|v| format!("{v:.0} px")) {
        b.size = size as u32;
    }
    let mut op = (b.idle_opacity * 100.0).round();
    if ui.slider_row(id("opacity"), "When idle", "How visible the button stays when you're not using it.", &mut op, 10.0, 100.0, 5.0, &|v| format!("{v:.0}%")) {
        b.idle_opacity = op / 100.0;
    }
    let mut fade = b.fade_after;
    if ui.slider_row(id("fade"), "Fade after", "Seconds before the button fades.", &mut fade, 1.0, 60.0, 1.0, &|v| format!("{v:.0} s")) {
        b.fade_after = fade;
    }
    let mut hold = b.hold_ms as f32;
    if ui.slider_row(id("hold"), "Hold to open", "How long to hold the button before the pie opens.", &mut hold, 120.0, 1000.0, 10.0, &|v| format!("{v:.0} ms")) {
        b.hold_ms = hold as u32;
    }
    let mut side = if d.state.edge == Edge::Left { 0 } else { 1 };
    if ui.choice_row(id("side"), "Side of the screen", "You can also drag the button to either side.", &["Left", "Right"], &mut side) {
        d.state.edge = if side == 0 { Edge::Left } else { Edge::Right };
        d.state_changed = true;
    }

    ui.section("Behaviour");
    ui.toggle_row(id("fullscreen"), "Hide in full screen", "Games and videos stay clear of the button.", &mut d.cfg.hide_on_fullscreen);
    ui.toggle_row(id("dots"), "Running dots", "A dot beside apps in the pie that are open.", &mut d.cfg.running_dots);
}

/// The button as it looks in use and when idle, at the chosen size.
fn button_preview(ui: &mut Ui, d: &Data) {
    let k = ui.k();
    let r = ui.row(104.0);
    ui.card(id("preview"), r, false);
    let s = (d.cfg.button.size as f32 * k).round().max(8.0);
    let Some(mut pm) = Pixmap::new(s as u32, s as u32) else { return };
    crate::pie::draw_button(&mut pm, s / 2.0, s / 2.0, s / 2.0 - 0.5, false);
    for (i, (label, alpha)) in [("In use", 1.0), ("Idle", d.cfg.button.idle_opacity)].into_iter().enumerate() {
        let cx = r.x + r.w * (0.3 + 0.4 * i as f32);
        let y = r.y + 12.0 * k + (56.0 * k - s.min(72.0 * k)) / 2.0;
        let paint = PixmapPaint { opacity: alpha, ..Default::default() };
        let top = y - ui.scroll;
        ui.pm.draw_pixmap((cx - s / 2.0) as i32, top as i32, pm.as_ref(), &paint, Transform::identity(), None);
        ui.text(R::new(cx - 60.0 * k, r.bottom() - 28.0 * k, 120.0 * k, 18.0 * k), label, F::Small, t::MUTED, 1);
    }
}

// ----- Downloads ----------------------------------------------------------------------------

pub fn downloads(ui: &mut Ui, d: &mut Data) {
    let k = ui.k();
    let px = (28.0 * k) as i32;
    ui.title("Downloads");
    ui.note("The Downloads item in the pie fans out your newest files beside the button.");

    let custom = d.cfg.downloads.path.clone().filter(|p| !p.trim().is_empty());
    let dir = d.downloads_dir.clone();
    let icon = d.icon(&dir, false, px);
    let value = custom.clone().unwrap_or_else(|| "Your Downloads folder".into());
    let mut buttons = vec![("Change…", Style::Secondary)];
    if custom.is_some() {
        buttons.push(("Use default", Style::Ghost));
    }
    match ui.action_row(id("dl-folder"), icon.as_ref(), "Folder", &value, &buttons) {
        Some(0) => d.ask = Some(Ask::DownloadsFolder),
        Some(1) => d.cfg.downloads.path = None,
        _ => {}
    }

    let mut n = d.cfg.downloads.items as f32;
    if ui.slider_row(id("dl-items"), "Files shown", "How many of the newest files the fan shows.", &mut n, 1.0, 12.0, 1.0, &|v| format!("{v:.0}")) {
        d.cfg.downloads.items = n as usize;
    }

    let custom_icon = d.cfg.downloads.icon.clone().filter(|p| !p.trim().is_empty());
    let icon = match &custom_icon {
        Some(c) => d.icon(c, true, px),
        None => d.icon(&dir, false, px),
    };
    let value = custom_icon.clone().unwrap_or_else(|| "The folder's own icon".into());
    let mut buttons = vec![("Change…", Style::Secondary)];
    if custom_icon.is_some() {
        buttons.push(("Use default", Style::Ghost));
    }
    match ui.action_row(id("dl-icon"), icon.as_ref(), "Icon in the pie", &value, &buttons) {
        Some(0) => d.ask = Some(Ask::DownloadsIcon),
        Some(1) => d.cfg.downloads.icon = None,
        _ => {}
    }

    ui.note("Folders open in the app Windows uses for folders: File Explorer, or the one you made the default.");
}

// ----- About and updates ----------------------------------------------------------------------

#[derive(Default)]
pub struct About {
    pub checking: bool,
    pub result: Option<Result<(Release, bool), String>>,
    /// What the update is doing right now.
    pub installing: Option<String>,
    pub install_error: Option<String>,
    /// The confirm box showing, if any.
    pub confirm: Option<Confirm>,
    /// Pier was removed from this PC: nothing may be saved again.
    pub removed: bool,
}

enum Work {
    Checked(Result<(Release, bool), String>),
    Status(String),
    Installed(Result<(), String>),
}

static WORK: Mutex<Vec<Work>> = Mutex::new(Vec::new());

fn post(hwnd: isize, w: Work) {
    if let Ok(mut q) = WORK.lock() {
        q.push(w);
    }
    unsafe {
        let _ = PostMessageW(HWND(hwnd as _), WM_APP_WORK, WPARAM(0), LPARAM(0));
    }
}

/// Takes in what the background work reported. Returns true when the window should close
/// (an update was installed and the new Pier is running).
pub fn work_done(d: &mut Data) -> bool {
    let items: Vec<Work> = WORK.lock().map(|mut q| q.drain(..).collect()).unwrap_or_default();
    let mut close = false;
    for w in items {
        match w {
            Work::Checked(r) => {
                d.about.checking = false;
                if let Ok((rel, newer)) = &r {
                    // Pier's button shows the dot from this too.
                    let mut s = config::load_state();
                    s.update_checked = update::now_secs();
                    s.update_available = newer.then(|| rel.version.clone());
                    config::save_state(&s);
                    system::tell_pier_to_reload();
                }
                d.about.result = Some(r);
            }
            Work::Status(s) => d.about.installing = Some(s),
            Work::Installed(Ok(())) => close = true,
            Work::Installed(Err(e)) => {
                d.about.installing = None;
                d.about.install_error = Some(e);
            }
        }
    }
    close
}

fn start_check(d: &mut Data) {
    d.about.checking = true;
    d.about.result = None;
    let hwnd = d.hwnd.0 as isize;
    std::thread::spawn(move || post(hwnd, Work::Checked(update::check())));
}

fn start_install(d: &mut Data, rel: Release) {
    d.about.installing = Some("Starting…".into());
    d.about.install_error = None;
    let hwnd = d.hwnd.0 as isize;
    std::thread::spawn(move || {
        let r = update::install(&rel, &|s| post(hwnd, Work::Status(s.into())));
        post(hwnd, Work::Installed(r));
    });
}

pub fn about(ui: &mut Ui, d: &mut Data) {
    let k = ui.k();
    ui.title("About");
    if d.about.removed {
        return removed(ui);
    }
    let r = ui.row(84.0);
    ui.card(id("about-head"), r, false);
    let s = 44.0 * k;
    if let Some(mut pm) = Pixmap::new(s as u32, s as u32) {
        crate::pie::draw_button(&mut pm, s / 2.0, s / 2.0, s / 2.0 - 0.5, false);
        ui.image(&pm, R::new(r.x + 20.0 * k, r.cy() - s / 2.0, s, s));
    }
    ui.text(R::new(r.x + 80.0 * k, r.cy() - 22.0 * k, r.w - 100.0 * k, 24.0 * k), "Pier", F::Strong, t::TEXT, 0);
    ui.text(
        R::new(r.x + 80.0 * k, r.cy() + 2.0 * k, r.w - 100.0 * k, 20.0 * k),
        &format!("Version {} · A floating button with a pie menu", update::VERSION),
        F::Small,
        t::MUTED,
        0,
    );

    ui.section("Updates");
    ui.toggle_row(id("auto-update"), "Check for updates automatically", "Once a day, from GitHub. Only Pier's version number is sent.", &mut d.cfg.check_updates);
    if let Some(e) = d.about.install_error.clone()
        && ui.banner(id("install-err"), t::WARN_BG, "The update wasn't installed", &e, &[("OK", Style::Secondary)]).is_some()
    {
        d.about.install_error = None;
    }
    if let Some(status) = d.about.installing.clone() {
        let r = ui.row(t::ROW_H_DESC);
        ui.card(id("installing"), r, false);
        ui.row_text(r, "Updating Pier", &status, r.w - 40.0 * k);
    } else if d.about.checking {
        let r = ui.row(t::ROW_H);
        ui.card(id("checking"), r, false);
        ui.row_text(r, "Checking for updates…", "", r.w - 40.0 * k);
    } else {
        match d.about.result.clone() {
            None => {
                if ui.action_row(id("check"), None, &format!("Pier {}", update::VERSION), "Look for a newer version now.", &[("Check for updates", Style::Secondary)]).is_some() {
                    start_check(d);
                }
            }
            Some(Ok((rel, true))) => {
                let notes = if rel.notes.trim().is_empty() { "No notes for this version.".to_string() } else { rel.notes.trim().to_string() };
                if update::can_verify() {
                    match ui.banner(id("available"), t::OK_BG, &format!("Pier {} is available", rel.version), &notes, &[("Update now", Style::Primary), ("Not now", Style::Ghost)]) {
                        Some(0) => start_install(d, rel),
                        Some(1) => d.about.result = None,
                        _ => {}
                    }
                } else {
                    let msg = format!("{notes}\n\nThis copy of Pier has no release key, so it can't check the download's signature. Get the new version from the releases page.");
                    match ui.banner(id("available"), t::OK_BG, &format!("Pier {} is available", rel.version), &msg, &[("Open releases page", Style::Primary)]) {
                        Some(0) => {
                            util::shell_open(&format!("https://github.com/{}/releases", update::REPO), None);
                        }
                        _ => {}
                    }
                }
            }
            Some(Ok((_, false))) => {
                if ui.action_row(id("check"), None, "You're up to date", &format!("Pier {} is the newest version.", update::VERSION), &[("Check again", Style::Secondary)]).is_some() {
                    start_check(d);
                }
            }
            Some(Err(e)) => {
                if ui.action_row(id("check"), None, "Couldn't check for updates", &e, &[("Try again", Style::Secondary)]).is_some() {
                    start_check(d);
                }
            }
        }
    }

    ui.section("Settings");
    let path = config::config_path().to_string_lossy().into_owned();
    match ui.action_row(id("file"), None, "Settings file", &path, &[("Open", Style::Secondary), ("Show in folder", Style::Ghost)]) {
        Some(0) => open_text(&path),
        Some(1) => util::show_in_folder(&path),
        _ => {}
    }
    if ui.action_row(id("reset"), None, "Restore defaults", "Start over with the default menu. You can undo this.", &[("Restore…", Style::Secondary)]).is_some() {
        d.about.confirm = Some(Confirm::Restore);
    }
    let repo = format!("https://github.com/{}", update::REPO);
    if ui.action_row(id("repo"), None, "Source code", &repo, &[("Open", Style::Ghost)]).is_some() {
        util::shell_open(&repo, None);
    }

    ui.section("Remove");
    if ui.action_row(id("remove"), None, "Remove Pier from this PC", "Closes Pier, turns off Start with Windows and deletes its settings. Then you delete the Pier folder.", &[("Remove…", Style::Secondary)]).is_some() {
        d.about.confirm = Some(Confirm::Remove);
    }
}

/// A question asked over the window before something hard to take back.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Confirm {
    Restore,
    Remove,
}

/// The confirm box, drawn over the whole window like the Add dialog.
pub fn confirm(ui: &mut Ui, d: &mut Data) {
    let Some(which) = d.about.confirm else { return };
    let (title, body, action) = match which {
        Confirm::Restore => ("Restore defaults?", "Your menu and settings go back to how they were on first run. You can undo this.", "Restore"),
        Confirm::Remove => (
            "Remove Pier from this PC?",
            "Pier closes, Start with Windows is turned off, and your settings are deleted. Then the Pier folder opens so you can delete it.",
            "Remove",
        ),
    };
    let k = ui.k();
    let (w, h) = (ui.view.w, ui.view.h);
    ui.fill(R::new(0.0, 0.0, w, h), 0.0, (0, 0, 0, 0.5));
    let pad = 24.0 * k;
    let bw = (440.0 * k).min(w - 40.0 * k);
    let lines = ui.mem.wrap(body, F::Body, bw - 2.0 * pad);
    let line_h = 22.0 * k;
    let bh = pad + 30.0 * k + lines.len() as f32 * line_h + 24.0 * k + 34.0 * k + pad;
    let b = R::new((w - bw) / 2.0, (h - bh) / 2.0, bw, bh);
    ui.fill(b, 10.0 * k, (38, 38, 44, 1.0));
    ui.stroke(b, 10.0 * k, 1.0, (255, 255, 255, 0.12));
    let x = b.x + pad;
    let mut y = b.y + pad;
    ui.text(R::new(x, y, bw - 2.0 * pad, 26.0 * k), title, F::Strong, t::TEXT, 0);
    y += 30.0 * k;
    for line in &lines {
        ui.text(R::new(x, y, bw - 2.0 * pad, line_h), line, F::Body, t::MUTED, 0);
        y += line_h;
    }
    y += 24.0 * k;
    let (aw, cw) = (ui.button_w(action), ui.button_w("Cancel"));
    let ax = b.right() - pad - aw;
    if ui.button(id("confirm-cancel"), R::new(ax - 8.0 * k - cw, y, cw, 34.0 * k), "Cancel", Style::Secondary) {
        d.about.confirm = None;
    }
    if ui.button(id("confirm-ok"), R::new(ax, y, aw, 34.0 * k), action, Style::Danger) {
        d.about.confirm = None;
        match which {
            Confirm::Restore => {
                let _ = config::write_atomic(&config::config_dir().join("config.backup.json"), &serde_json::to_string_pretty(&d.cfg).unwrap_or_default());
                d.cfg = config::defaults();
                d.toast("Settings restored to defaults".into(), true);
            }
            Confirm::Remove => {
                remove_from_pc();
                d.about.removed = true;
            }
        }
    }
}

/// After "Remove Pier from this PC": the only thing left to do is close the window.
fn removed(ui: &mut Ui) {
    let k = ui.k();
    let r = ui.row(84.0);
    ui.card(id("removed"), r, false);
    ui.text(R::new(r.x + 20.0 * k, r.cy() - 22.0 * k, r.w - 40.0 * k, 24.0 * k), "Pier is removed from this PC", F::Strong, t::TEXT, 0);
    ui.text(R::new(r.x + 20.0 * k, r.cy() + 2.0 * k, r.w - 40.0 * k, 20.0 * k), "To finish, delete the Pier folder. It's open in another window.", F::Small, t::MUTED, 0);
    if ui.action_row(id("removed-close"), None, "Close this window", "Nothing else is left to do here.", &[("Close", Style::Primary)]).is_some() {
        unsafe { windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0) };
    }
}

/// Undoes everything Pier wrote outside its folder, then shows the folder for the user to delete.
/// No self-delete: that trick looks like malware to antivirus.
fn remove_from_pc() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    if let Some(h) = system::pier_window() {
        unsafe {
            let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        for _ in 0..50 {
            if system::pier_window().is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    system::set_autostart(false);
    let _ = std::fs::remove_dir_all(config::config_dir());
    let _ = std::fs::remove_dir_all(config::appdata_dir());
    let _ = std::fs::remove_file(std::env::temp_dir().join("pier.log"));
    if let Ok(exe) = std::env::current_exe()
        && let Some(folder) = exe.parent()
    {
        util::show_in_folder(&folder.to_string_lossy());
    }
}

fn open_text(path: &str) {
    if !util::shell_open(path, None) {
        util::shell_open("notepad.exe", Some(&util::quote_arg(path)));
    }
}

// ----- config.json can't be read --------------------------------------------------------------

pub fn broken(ui: &mut Ui, d: &mut Data, err: &str) {
    ui.title("Your settings need fixing");
    let path = config::config_path().to_string_lossy().into_owned();
    let good = config::last_good_path().exists();
    let mut buttons = vec![("Open the file", Style::Primary)];
    if good {
        buttons.push(("Use last good settings", Style::Secondary));
    }
    buttons.push(("Start fresh", Style::Danger));
    let hit = ui.banner(id("broken"), t::WARN_BG, "Pier couldn't read config.json", &format!("{path}\n\n{err}"), &buttons);
    let fresh = buttons.len() - 1;
    match hit {
        Some(0) => open_text(&path),
        Some(i) if i == fresh => {
            // Keep the broken file, in case it has something worth copying back.
            let _ = std::fs::copy(config::config_path(), config::config_dir().join("config.broken.json"));
            let _ = config::save(&config::defaults());
            d.reload_from_disk();
            system::tell_pier_to_reload();
        }
        Some(1) if good => {
            if let Ok(text) = std::fs::read_to_string(config::last_good_path()) {
                let _ = std::fs::copy(config::config_path(), config::config_dir().join("config.broken.json"));
                let _ = config::write_atomic(&config::config_path(), &text);
            }
            d.reload_from_disk();
            system::tell_pier_to_reload();
        }
        _ => {}
    }
    ui.note("Pier keeps using the last settings it could read. When the file is fixed, this page goes back to normal by itself. \"Start fresh\" and \"Use last good settings\" keep the broken file as config.broken.json.");
}
