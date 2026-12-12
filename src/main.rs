#![windows_subsystem = "windows"]
//! Pier: a floating button for Windows that opens a pie menu, like AssistiveTouch on iPhone.
//!
//! Press the button and flick toward an item (or click, then click an item). Drag it to move it;
//! it snaps to the nearest side of the screen.

mod art;
mod config;
mod icons;
mod label;
mod layered;
mod pie;
mod settings;
mod stack;
mod system;
mod thumbs;
mod update;
mod util;
mod winlist;

use config::{Action, Config, Edge, MenuItem, State};
use layered::Dib;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::SystemTime;
use tiny_skia::{Color, Pixmap};
use util::{WM_MOUSELEAVE, shell_open, wide};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

const HOLD_TIMER: usize = 1;
const ANIM_TIMER: usize = 2;
const REFRESH_TIMER: usize = 3;
const FADE_TIMER: usize = 4;
const UNHIDE_TIMER: usize = 5;
const HINT_TIMER: usize = 6;

const UPDATE_TIMER: usize = 7;
const CLEANUP_TIMER: usize = 8;

use system::{WM_APP_RELOAD, WM_APP_SHOW, WM_APP_UPDATE};

const CLASS: &str = system::PIER_CLASS;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Idle,
    /// Pressed on the button; becomes a drag or opens the pie.
    Pressed { x: i32, y: i32 },
    Dragging { off_x: f32, off_y: f32 },
    /// The pie is open. `held`: the mouse button is down. `sticky`: stays open after release.
    /// `left_dead`: the pointer has left the dead zone since the press.
    Open { held: bool, sticky: bool, left_dead: bool },
}

/// One slice in the open pie.
struct Entry {
    action: Action,
    name: String,
    icon: Option<Pixmap>,
    windows: Vec<HWND>,
}

struct App {
    hwnd: HWND,
    cfg: Config,
    cfg_mtime: Option<SystemTime>,
    state: State,
    dpi: u32,
    mode: Mode,
    /// Top-left of the button on screen, and where it is gliding to.
    bx: f32,
    by: f32,
    glide: Option<(f32, f32)>,
    alpha: f32,
    alpha_target: f32,
    tracking: bool,
    hovering: bool,
    /// Window rectangle on screen (the button, or the whole pie while open).
    win: RECT,
    pixmap: Pixmap,
    dib: Option<Dib>,
    /// Menu levels: the top menu, then each submenu opened from it.
    levels: Vec<Vec<MenuItem>>,
    entries: Vec<Entry>,
    geo: Option<pie::Geometry>,
    selected: Option<usize>,
    prev_fg: HWND,
    icon_cache: HashMap<String, Option<Pixmap>>,
    exe_cache: HashMap<u32, String>,
    wins: Vec<winlist::AppWindow>,
    own_pid: u32,
    trash_full: bool,
    downloads_dir: String,
    hidden_fullscreen: bool,
    hidden_user: bool,
    anim_on: bool,
    update_running: bool,
}

/// The background update check's answer: the newer version, if any.
static UPDATE_RESULT: std::sync::Mutex<Option<Result<Option<String>, String>>> = std::sync::Mutex::new(None);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static SHELLHOOK: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Runs `f` on the app unless it is already busy (a message sent while handling another one).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| {
        let mut g = a.try_borrow_mut().ok()?;
        g.as_mut().map(f)
    })
}

fn trash_has_items() -> bool {
    unsafe {
        let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        SHQueryRecycleBinW(PCWSTR::null(), &mut info).is_ok() && info.i64NumItems > 0
    }
}

fn work_area() -> RECT {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        mi.rcWork
    }
}

fn cursor() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}

fn key_of(path: &str) -> String {
    icons::resolve_target(path).to_ascii_lowercase()
}

impl App {
    fn k(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    fn bsize(&self) -> f32 {
        (self.cfg.button.size as f32 * self.k()).round()
    }

    fn margin(&self) -> f32 {
        (6.0 * self.k()).round()
    }

    fn edge_x(&self, edge: Edge) -> f32 {
        let wa = work_area();
        match edge {
            Edge::Left => wa.left as f32 + self.margin(),
            Edge::Right => wa.right as f32 - self.margin() - self.bsize(),
        }
    }

    fn clamp_y(&self, y: f32) -> f32 {
        let wa = work_area();
        y.clamp(wa.top as f32 + self.margin(), (wa.bottom as f32 - self.margin() - self.bsize()).max(wa.top as f32))
    }

    /// Puts the button where it was last left.
    fn place_from_state(&mut self) {
        let wa = work_area();
        self.bx = self.edge_x(self.state.edge);
        self.by = self.clamp_y(wa.top as f32 + self.state.y * (wa.bottom - wa.top) as f32 - self.bsize() / 2.0);
        self.glide = None;
    }

    fn hub(&self) -> (f32, f32) {
        let b = self.bsize();
        (self.bx + b / 2.0, self.by + b / 2.0)
    }

    fn button_rect(&self) -> RECT {
        let b = self.bsize() as i32;
        let (x, y) = (self.bx.round() as i32, self.by.round() as i32);
        RECT { left: x, top: y, right: x + b, bottom: y + b }
    }

    fn resize(&mut self, r: RECT) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w != self.win.right - self.win.left || h != self.win.bottom - self.win.top {
            self.pixmap = Pixmap::new(w.max(1) as u32, h.max(1) as u32).expect("pixmap");
            self.dib = None;
        }
        self.win = r;
    }

    // ----- drawing -----------------------------------------------------------------------

    fn render(&mut self) {
        match self.mode {
            Mode::Open { .. } => {
                let Some(g) = &self.geo else { return };
                let views: Vec<pie::SliceView> = self
                    .entries
                    .iter()
                    .map(|e| pie::SliceView { icon: e.icon.as_ref(), running: self.cfg.running_dots && !e.windows.is_empty() })
                    .collect();
                let edge = self.state.edge;
                let depth = self.levels.len().saturating_sub(1);
                pie::draw_pie(&mut self.pixmap, g, &views, self.selected, edge, depth);
            }
            _ => {
                let r = self.button_rect();
                self.resize(r);
                let pressed = matches!(self.mode, Mode::Pressed { .. } | Mode::Dragging { .. });
                let b = self.bsize();
                self.pixmap.fill(Color::TRANSPARENT);
                pie::draw_button(&mut self.pixmap, b / 2.0, b / 2.0, b / 2.0 - 0.5, pressed);
                if self.state.update_available.is_some() {
                    pie::draw_badge(&mut self.pixmap, b / 2.0, b / 2.0, b / 2.0 - 0.5);
                }
            }
        }
        self.present();
    }

    fn present(&mut self) {
        layered::present(self.hwnd, &self.pixmap, &mut self.dib, self.win.left, self.win.top, self.alpha);
    }

    fn start_anim(&mut self) {
        if !self.anim_on {
            self.anim_on = true;
            unsafe {
                SetTimer(self.hwnd, ANIM_TIMER, 15, None);
            }
        }
    }

    fn anim_step(&mut self) {
        let mut moving = false;
        let d = self.alpha_target - self.alpha;
        if d.abs() > 0.01 {
            self.alpha += d.signum() * d.abs().min(0.08);
            moving = true;
        } else {
            self.alpha = self.alpha_target;
        }
        if let Some((tx, ty)) = self.glide {
            let (dx, dy) = (tx - self.bx, ty - self.by);
            if dx.abs() + dy.abs() > 0.6 {
                self.bx += dx * 0.3;
                self.by += dy * 0.3;
                moving = true;
            } else {
                self.bx = tx;
                self.by = ty;
                self.glide = None;
            }
            if self.mode == Mode::Idle {
                let r = self.button_rect();
                self.resize(r);
            }
        }
        self.present();
        if !moving {
            self.anim_on = false;
            unsafe {
                let _ = KillTimer(self.hwnd, ANIM_TIMER);
            }
        }
    }

    fn wake(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, FADE_TIMER);
        }
        self.alpha_target = 1.0;
        self.start_anim();
    }

    fn schedule_fade(&mut self) {
        unsafe {
            SetTimer(self.hwnd, FADE_TIMER, (self.cfg.button.fade_after * 1000.0) as u32, None);
        }
    }

    fn fade(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, FADE_TIMER);
        }
        if self.mode == Mode::Idle && !self.hovering {
            self.alpha_target = self.cfg.button.idle_opacity;
            self.start_anim();
        }
    }

    fn update_visibility(&mut self) {
        let hide = self.hidden_fullscreen || self.hidden_user;
        unsafe {
            let shown = IsWindowVisible(self.hwnd).as_bool();
            if hide && shown {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                label::hide();
            } else if !hide && !shown {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }

    fn check_fullscreen(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        let fs = self.cfg.hide_on_fullscreen && fg != self.hwnd && winlist::is_fullscreen(fg);
        if fs != self.hidden_fullscreen {
            self.hidden_fullscreen = fs;
            if fs && matches!(self.mode, Mode::Open { .. }) {
                self.close_pie(false);
            }
            self.update_visibility();
        }
    }

    // ----- the pie -----------------------------------------------------------------------

    fn make_entry(&mut self, item: &MenuItem, px: i32) -> Entry {
        let windows = match &item.action {
            Action::Open { path, .. } => {
                let key = key_of(path);
                self.wins.iter().filter(|w| w.key == key).map(|w| w.hwnd).collect()
            }
            _ => Vec::new(),
        };
        let (name, icon) = art::item_look(item, &self.cfg, &self.downloads_dir, self.trash_full, px, &mut self.icon_cache);
        Entry { action: item.action.clone(), name, icon, windows }
    }

    /// Lays out the current menu level around the hub and sizes the window to fit it.
    fn build_level(&mut self) {
        let items = art::fit_level(self.levels.last().map(|v| v.as_slice()).unwrap_or(&[]));
        let k = self.k();
        let (hx, hy) = self.hub();
        let wa = work_area();
        let g = pie::layout(items.len(), self.state.edge, k, self.bsize() / 2.0, hy - wa.top as f32, wa.bottom as f32 - hy);
        let px = g.icon;
        self.entries = items.iter().map(|it| self.make_entry(it, px)).collect();
        let side = g.side();
        let left = (hx - side as f32 / 2.0).round() as i32;
        let top = (hy - side as f32 / 2.0).round() as i32;
        self.resize(RECT { left, top, right: left + side, bottom: top + side });
        self.geo = Some(g);
        self.selected = None;
        label::hide();
    }

    fn set_activatable(&self, on: bool) {
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let na = WS_EX_NOACTIVATE.0 as isize;
            let _ = SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, if on { ex & !na } else { ex | na });
        }
    }

    fn open_pie(&mut self, sticky: bool) {
        unsafe {
            let _ = KillTimer(self.hwnd, HOLD_TIMER);
            let _ = KillTimer(self.hwnd, HINT_TIMER);
        }
        self.glide = None;
        let fg = unsafe { GetForegroundWindow() };
        if fg != self.hwnd {
            self.prev_fg = fg;
        }
        self.wins = winlist::app_windows(self.own_pid, &mut self.exe_cache);
        self.trash_full = trash_has_items();
        self.levels = vec![self.cfg.menu().to_vec()];
        self.mode = Mode::Open { held: !sticky, sticky, left_dead: false };
        self.alpha = 1.0;
        self.alpha_target = 1.0;
        self.build_level();
        self.render();
        self.set_activatable(true);
        unsafe {
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    fn close_pie(&mut self, restore_focus: bool) {
        if !matches!(self.mode, Mode::Open { .. }) {
            return;
        }
        self.mode = Mode::Idle;
        self.levels.clear();
        self.entries.clear();
        self.geo = None;
        self.selected = None;
        label::hide();
        unsafe {
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
        }
        self.set_activatable(false);
        self.render();
        if restore_focus && unsafe { GetForegroundWindow() } == self.hwnd && !self.prev_fg.is_invalid() {
            unsafe { activate(self.prev_fg) };
        }
        self.hovering = false;
        self.schedule_fade();
    }

    /// Opens a submenu in place, or goes back one level (`None`).
    fn change_level(&mut self, items: Option<Vec<MenuItem>>) {
        match items {
            Some(v) => self.levels.push(v),
            None => {
                self.levels.pop();
            }
        }
        if let Mode::Open { held, .. } = self.mode {
            self.mode = Mode::Open { held, sticky: true, left_dead: false };
        }
        self.build_level();
        self.render();
    }

    fn set_selected(&mut self, sel: Option<usize>) {
        if sel == self.selected {
            return;
        }
        self.selected = sel;
        self.render();
        match (sel, &self.geo) {
            (Some(i), Some(g)) => {
                let s = &g.slots[i];
                let (hx, hy) = self.hub();
                // Beside the slice, on the side away from the button, so it covers no other slice.
                let to_left = self.state.edge == Edge::Right;
                let reach = g.item_r * 1.12 + 6.0 * g.k;
                let x = hx + s.x + if to_left { -reach } else { reach };
                let place = label::Place::Beside { x: x as i32, cy: (hy + s.y) as i32, to_left };
                label::show_at(&self.entries[i].name, place, self.dpi);
            }
            _ => label::hide(),
        }
    }

    fn pointer_from_hub(&self, sx: i32, sy: i32) -> (f32, f32) {
        let (hx, hy) = self.hub();
        (sx as f32 - hx, sy as f32 - hy)
    }

    /// What choosing slice `i` does. Submenus open here; everything else closes the pie first.
    fn choose(&mut self, i: usize) -> Do {
        let Some(e) = self.entries.get(i) else { return Do::Nothing };
        let action = e.action.clone();
        let windows = e.windows.clone();
        if let Action::Submenu { items } = action {
            self.change_level(Some(items));
            return Do::Nothing;
        }
        let prev = self.prev_fg;
        let anchor = self.button_rect();
        self.close_pie(false);
        match action {
            Action::Open { path, args } => {
                let wins: Vec<HWND> = windows.into_iter().filter(|&w| unsafe { IsWindow(w).as_bool() }).collect();
                if wins.is_empty() {
                    return Do::Launch(path, args);
                }
                match switch_to(&wins, prev, unsafe { IsIconic(prev).as_bool() }) {
                    (w, true) => Do::Minimize(w),
                    (w, false) => Do::Activate(w),
                }
            }
            Action::Start => Do::Start,
            Action::RecycleBin => Do::RecycleBin,
            Action::Downloads => Do::Downloads(stack::OpenRequest {
                dir: self.downloads_dir.clone(),
                max: self.cfg.downloads.items,
                anchor,
                dpi: self.dpi,
            }),
            Action::Submenu { .. } => Do::Nothing,
        }
    }

    // ----- settings ----------------------------------------------------------------------

    fn apply_config(&mut self, cfg: Config) {
        self.cfg = cfg;
        self.downloads_dir =
            self.cfg.downloads.path.clone().filter(|p| !p.trim().is_empty()).unwrap_or_else(system::downloads_folder);
        self.icon_cache.clear();
        if matches!(self.mode, Mode::Open { .. }) {
            self.close_pie(false);
        }
        self.place_from_state();
        self.render();
    }

    fn reload_config(&mut self) -> Option<String> {
        self.cfg_mtime = config::modified_time();
        let (cfg, err) = config::load();
        if err.is_none() {
            self.apply_config(cfg);
        }
        err
    }

    /// Looks for a new version in the background, at most once a day, if allowed.
    fn maybe_check_for_update(&mut self) {
        // Forget an offer this version already satisfies (after updating).
        if self.state.update_available.as_deref().is_some_and(|v| !update::is_newer(v, update::VERSION)) {
            self.state.update_available = None;
            config::save_state(&self.state);
            self.render();
        }
        let due = update::now_secs().saturating_sub(self.state.update_checked) >= 24 * 60 * 60;
        if !self.cfg.check_updates || !due || self.update_running {
            return;
        }
        self.update_running = true;
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let r = update::check().map(|(rel, newer)| newer.then_some(rel.version));
            if let Ok(mut slot) = UPDATE_RESULT.lock() {
                *slot = Some(r);
            }
            unsafe {
                let _ = PostMessageW(HWND(hwnd as _), WM_APP_UPDATE, WPARAM(0), LPARAM(0));
            }
        });
    }

    /// After a drag: glide to the nearest side and remember the spot.
    fn snap(&mut self) {
        let wa = work_area();
        let b = self.bsize();
        let cx = self.bx + b / 2.0;
        self.state.edge = if cx > (wa.left + wa.right) as f32 / 2.0 { Edge::Right } else { Edge::Left };
        let ty = self.clamp_y(self.by);
        self.state.y = ((ty + b / 2.0 - wa.top as f32) / (wa.bottom - wa.top).max(1) as f32).clamp(0.0, 1.0);
        config::save_state(&self.state);
        self.glide = Some((self.edge_x(self.state.edge), ty));
        self.mode = Mode::Idle;
        self.render();
        self.start_anim();
        self.schedule_fade();
    }
}

/// Work to do once the app is no longer borrowed (these can run their own message loops).
/// Choosing an app that's open: its window to bring forward, and whether to minimize it instead.
/// `wins` is front to back. If the app is already in front: with one window, minimize it; with
/// several, bring the backmost one forward, so each choice goes to the next window (A, B, C → C,
/// then B, then A) instead of flipping between the front two.
fn switch_to<T: Copy + PartialEq>(wins: &[T], front: T, front_minimized: bool) -> (T, bool) {
    if !wins.contains(&front) || front_minimized {
        return (wins[0], false);
    }
    if wins.len() == 1 { (front, true) } else { (wins[wins.len() - 1], false) }
}

#[cfg(test)]
mod switch_tests {
    use super::switch_to;

    /// Applies a choice to the window order (front first), like Windows would.
    fn bring_forward(wins: &mut Vec<u32>, w: u32) {
        wins.retain(|&x| x != w);
        wins.insert(0, w);
    }

    #[test]
    fn cycles_through_every_window() {
        let mut wins = vec![1, 2, 3];
        let mut seen = Vec::new();
        for _ in 0..3 {
            let (w, minimize) = switch_to(&wins, wins[0], false);
            assert!(!minimize);
            seen.push(w);
            bring_forward(&mut wins, w);
        }
        seen.sort();
        assert_eq!(seen, [1, 2, 3]);
    }

    #[test]
    fn one_window_minimizes_and_others_come_forward() {
        assert_eq!(switch_to(&[7], 7, false), (7, true));
        assert_eq!(switch_to(&[7, 8], 7, false), (8, false));
        // Another app is in front, or the app's window is minimized: bring its front window.
        assert_eq!(switch_to(&[7, 8], 9, false), (7, false));
        assert_eq!(switch_to(&[7, 8], 7, true), (7, false));
    }
}

enum Do {
    Nothing,
    Launch(String, Option<String>),
    Activate(HWND),
    Minimize(HWND),
    Start,
    RecycleBin,
    Downloads(stack::OpenRequest),
    PierMenu,
}

fn run(d: Do) {
    match d {
        Do::Nothing => {}
        Do::Launch(p, a) => {
            shell_open(&p, a.as_deref());
        }
        Do::Activate(h) => unsafe { activate(h) },
        Do::Minimize(h) => unsafe {
            let _ = PostMessageW(h, WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
        },
        Do::Start => press_start(),
        Do::RecycleBin => {
            shell_open("shell:RecycleBinFolder", None);
        }
        Do::Downloads(req) => stack::open(req),
        Do::PierMenu => pier_menu(),
    }
}

unsafe fn activate(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        if !SetForegroundWindow(hwnd).as_bool() {
            // Windows only lets the app that got the last input change the foreground
            // window; a harmless Alt tap makes that true.
            let inputs = [
                INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MENU, ..Default::default() } } },
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MENU, dwFlags: KEYEVENTF_KEYUP, ..Default::default() } },
                },
            ];
            SendInput(&inputs, size_of::<INPUT>() as i32);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

/// Opens the Start menu (a tap of the Windows key).
fn press_start() {
    unsafe {
        let inputs = [
            INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_LWIN, ..Default::default() } } },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_LWIN, dwFlags: KEYEVENTF_KEYUP, ..Default::default() } },
            },
        ];
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

// ----- taskbar: the dock version hid it; put it back once -----------------------------------

fn tray_window() -> HWND {
    let c = wide("Shell_TrayWnd");
    unsafe { FindWindowW(PCWSTR(c.as_ptr()), PCWSTR::null()).unwrap_or_default() }
}

fn restore_taskbar_once() {
    let file = config::config_dir().join("taskbar-before-pier.txt");
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    let was = text.trim() == "1";
    unsafe {
        let mut abd = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: tray_window(), ..Default::default() };
        let now = SHAppBarMessage(ABM_GETSTATE, &mut abd) as u32 & ABS_AUTOHIDE != 0;
        if now != was {
            abd.lParam = LPARAM(if was { ABS_AUTOHIDE as isize } else { 0 });
            SHAppBarMessage(ABM_SETSTATE, &mut abd);
        }
    }
    let _ = std::fs::remove_file(file);
}

// ----- the Pier menu (right-click on the button) --------------------------------------------

fn message_box(text: &str) {
    let t = wide(text);
    let c = wide("Pier");
    unsafe {
        MessageBoxW(HWND::default(), PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), MB_ICONWARNING | MB_OK);
    }
}

const M_SETTINGS: usize = 1;
const M_UPDATE: usize = 2;
const M_AUTOSTART: usize = 3;
const M_HIDE: usize = 4;
const M_QUIT: usize = 5;

fn pier_menu() {
    let Some(hwnd) = with_app(|a| {
        label::hide();
        a.wake();
        a.set_activatable(true);
        a.hwnd
    }) else {
        return;
    };
    let pt = cursor();
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let add = |id: usize, text: &str, flags: MENU_ITEM_FLAGS| {
            let t = wide(text);
            let _ = AppendMenuW(menu, MF_STRING | flags, id, PCWSTR(t.as_ptr()));
        };
        add(M_SETTINGS, "Settings…", MF_ENABLED);
        if let Some(Some(v)) = with_app(|a| a.state.update_available.clone()) {
            add(M_UPDATE, &format!("Update to {v}…"), MF_ENABLED);
        }
        add(M_AUTOSTART, "Start with Windows", if system::autostart_enabled() { MF_CHECKED } else { MF_UNCHECKED });
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        add(M_HIDE, "Hide for 1 hour", MF_ENABLED);
        add(M_QUIT, "Quit Pier", MF_ENABLED);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        with_app(|a| {
            a.set_activatable(false);
            a.schedule_fade();
        });
        match cmd {
            M_SETTINGS => system::open_settings(None),
            M_UPDATE => system::open_settings(Some("about")),
            M_AUTOSTART => system::set_autostart(!system::autostart_enabled()),
            M_HIDE => {
                with_app(|a| {
                    a.hidden_user = true;
                    a.update_visibility();
                    SetTimer(a.hwnd, UNHIDE_TIMER, 60 * 60 * 1000, None);
                });
            }
            M_QUIT => {
                let _ = DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

// ----- mouse and window messages ------------------------------------------------------------

fn screen_pt(win: RECT, lp: LPARAM) -> (i32, i32) {
    (win.left + util::lo_word(lp.0), win.top + util::hi_word(lp.0))
}

fn on_mouse_move(lp: LPARAM) {
    with_app(|a| {
        let (sx, sy) = screen_pt(a.win, lp);
        if !a.tracking {
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: a.hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
            a.tracking = true;
        }
        match a.mode {
            Mode::Idle => {
                if !a.hovering {
                    a.hovering = true;
                    a.wake();
                }
            }
            Mode::Pressed { x, y } => {
                let moved = ((sx - x).pow(2) + (sy - y).pow(2)) as f32;
                if moved.sqrt() > 6.0 * a.k() {
                    unsafe {
                        let _ = KillTimer(a.hwnd, HOLD_TIMER);
                        let _ = KillTimer(a.hwnd, HINT_TIMER);
                    }
                    label::hide();
                    a.mode = Mode::Dragging { off_x: x as f32 - a.bx, off_y: y as f32 - a.by };
                }
            }
            Mode::Dragging { off_x, off_y } => {
                let wa = work_area();
                let b = a.bsize();
                a.bx = (sx as f32 - off_x).clamp(wa.left as f32, (wa.right as f32 - b).max(wa.left as f32));
                a.by = a.clamp_y(sy as f32 - off_y);
                let r = a.button_rect();
                a.resize(r);
                a.present();
            }
            Mode::Open { held, sticky, left_dead } => {
                let Some(g) = &a.geo else { return };
                let (dx, dy) = a.pointer_from_hub(sx, sy);
                let out = (dx * dx + dy * dy).sqrt() >= g.dead;
                let sel = pie::pick(g, dx, dy);
                a.mode = Mode::Open { held, sticky, left_dead: left_dead || out };
                a.set_selected(sel);
            }
        }
    });
}

fn on_lbutton_down() {
    with_app(|a| {
        let p = cursor();
        unsafe {
            let _ = SetCapture(a.hwnd);
        }
        match a.mode {
            Mode::Idle => {
                a.mode = Mode::Pressed { x: p.x, y: p.y };
                a.wake();
                a.render();
                unsafe {
                    SetTimer(a.hwnd, HOLD_TIMER, a.cfg.button.hold_ms, None);
                }
            }
            Mode::Open { sticky, left_dead, .. } => {
                a.mode = Mode::Open { held: true, sticky, left_dead };
            }
            _ => {}
        }
    });
}

fn on_lbutton_up() {
    let d = with_app(|a| {
        let p = cursor();
        let mode = a.mode;
        unsafe {
            let _ = KillTimer(a.hwnd, HOLD_TIMER);
        }
        match mode {
            Mode::Pressed { .. } => {
                // A click: open the pie and leave it open.
                unsafe {
                    let _ = ReleaseCapture();
                }
                a.open_pie(true);
                Do::Nothing
            }
            Mode::Dragging { .. } => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                a.snap();
                Do::Nothing
            }
            Mode::Open { sticky, left_dead, .. } => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let (dx, dy) = a.pointer_from_hub(p.x, p.y);
                let in_hub = a.geo.as_ref().is_some_and(|g| (dx * dx + dy * dy).sqrt() < g.dead);
                if let Some(i) = a.selected {
                    return a.choose(i);
                }
                if !sticky {
                    // First release after holding: stay open if the pointer never left the
                    // middle (a slow click), close if it went out and came back.
                    if left_dead {
                        a.close_pie(true);
                    } else {
                        a.mode = Mode::Open { held: false, sticky: true, left_dead: false };
                    }
                } else if in_hub {
                    if a.levels.len() > 1 {
                        a.change_level(None);
                    } else {
                        a.close_pie(true);
                    }
                } else {
                    a.mode = Mode::Open { held: false, sticky: true, left_dead };
                }
                Do::Nothing
            }
            Mode::Idle => Do::Nothing,
        }
    });
    run(d.unwrap_or(Do::Nothing));
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let shellhook = SHELLHOOK.with(|s| s.get());
        if msg == shellhook && shellhook != 0 {
            let code = (wp.0 & 0x7fff) as u32;
            if code == HSHELL_WINDOWACTIVATED {
                with_app(|a| a.check_fullscreen());
            }
            return LRESULT(0);
        }
        match msg {
            WM_MOUSEACTIVATE => {
                let open = with_app(|a| matches!(a.mode, Mode::Open { .. })).unwrap_or(false);
                LRESULT(if open { MA_ACTIVATE } else { MA_NOACTIVATE } as isize)
            }
            WM_MOUSEMOVE => {
                on_mouse_move(lp);
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with_app(|a| {
                    a.tracking = false;
                    match a.mode {
                        Mode::Idle => {
                            a.hovering = false;
                            a.schedule_fade();
                        }
                        Mode::Open { held: false, .. } => a.set_selected(None),
                        _ => {}
                    }
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                on_lbutton_down();
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                on_lbutton_up();
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                // Something else took the mouse (a system dialog, Alt+Tab).
                with_app(|a| match a.mode {
                    Mode::Pressed { .. } => {
                        let _ = KillTimer(hwnd, HOLD_TIMER);
                        a.mode = Mode::Idle;
                        a.render();
                    }
                    Mode::Dragging { .. } => a.snap(),
                    Mode::Open { held: true, left_dead, .. } => a.mode = Mode::Open { held: false, sticky: true, left_dead },
                    _ => {}
                });
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let d = with_app(|a| {
                    if matches!(a.mode, Mode::Open { .. }) {
                        a.close_pie(true);
                        Do::Nothing
                    } else {
                        Do::PierMenu
                    }
                });
                run(d.unwrap_or(Do::Nothing));
                LRESULT(0)
            }
            WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => {
                with_app(|a| {
                    if a.levels.len() > 1 {
                        a.change_level(None);
                    } else {
                        a.close_pie(true);
                    }
                });
                LRESULT(0)
            }
            WM_ACTIVATE => {
                if (wp.0 & 0xffff) as u32 == WA_INACTIVE {
                    with_app(|a| a.close_pie(false));
                }
                LRESULT(0)
            }
            WM_TIMER => {
                match wp.0 {
                    HOLD_TIMER => {
                        with_app(|a| {
                            if matches!(a.mode, Mode::Pressed { .. }) {
                                a.open_pie(false);
                            }
                        });
                    }
                    ANIM_TIMER => {
                        with_app(|a| a.anim_step());
                    }
                    FADE_TIMER => {
                        with_app(|a| a.fade());
                    }
                    HINT_TIMER => {
                        let _ = KillTimer(hwnd, HINT_TIMER);
                        label::hide();
                    }
                    UPDATE_TIMER => {
                        // First run a minute after start, then hourly; checks at most once a day.
                        SetTimer(hwnd, UPDATE_TIMER, 60 * 60 * 1000, None);
                        with_app(|a| a.maybe_check_for_update());
                    }
                    CLEANUP_TIMER => {
                        if update::cleanup_old() {
                            let _ = KillTimer(hwnd, CLEANUP_TIMER);
                        }
                    }
                    UNHIDE_TIMER => {
                        let _ = KillTimer(hwnd, UNHIDE_TIMER);
                        with_app(|a| {
                            a.hidden_user = false;
                            a.update_visibility();
                        });
                    }
                    REFRESH_TIMER => {
                        let err = with_app(|a| {
                            a.check_fullscreen();
                            if config::modified_time() != a.cfg_mtime && a.mode == Mode::Idle { a.reload_config() } else { None }
                        })
                        .flatten();
                        if err.is_some() {
                            system::open_settings(Some("error"));
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_APP_SHOW => {
                let _ = KillTimer(hwnd, UNHIDE_TIMER);
                with_app(|a| {
                    a.hidden_user = false;
                    a.update_visibility();
                    a.wake();
                    a.schedule_fade();
                });
                LRESULT(0)
            }
            WM_APP_RELOAD => {
                let err = with_app(|a| {
                    let y = a.state.y;
                    a.state = config::load_state();
                    if a.mode != Mode::Idle {
                        a.state.y = y;
                    }
                    let e = a.reload_config();
                    a.render();
                    a.wake();
                    a.schedule_fade();
                    e
                })
                .flatten();
                if err.is_some() {
                    system::open_settings(Some("error"));
                }
                LRESULT(0)
            }
            WM_APP_UPDATE => {
                let result = UPDATE_RESULT.lock().ok().and_then(|mut r| r.take());
                with_app(|a| {
                    a.update_running = false;
                    if let Some(Ok(newer)) = result {
                        a.state.update_checked = update::now_secs();
                        a.state.update_available = newer;
                        config::save_state(&a.state);
                        if a.mode == Mode::Idle {
                            a.render();
                        }
                    }
                });
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let dpi = ((wp.0 >> 16) & 0xffff) as u32;
                with_app(|a| {
                    a.dpi = dpi.max(96);
                    a.icon_cache.clear();
                    a.close_pie(false);
                    a.place_from_state();
                    a.render();
                });
                LRESULT(0)
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
                with_app(|a| {
                    if a.mode == Mode::Idle {
                        a.place_from_state();
                        a.render();
                    }
                });
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // Needed for dragging files out of the Downloads fan.
        let _ = windows::Win32::System::Ole::OleInitialize(None);

        // `pier.exe --thumbs <size>`: the thumbnail helper (see thumbs.rs).
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some("--thumbs") {
            let px = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(64).clamp(16, 512);
            thumbs::run_helper(px);
            return;
        }
        // `pier.exe --settings [page]`: the settings window, in its own process (see settings/).
        if args.get(1).map(String::as_str) == Some("--settings") {
            settings::run(args.get(2).map(String::as_str));
            return;
        }

        // Opened straight from the zip: Windows ran a temporary copy, and settings saved beside it
        // would be lost.
        let full = |p: std::path::PathBuf| std::fs::canonicalize(&p).unwrap_or(p);
        if std::env::current_exe().is_ok_and(|e| system::inside_archive(&full(e), &full(std::env::temp_dir()))) {
            message_box("Extract the Pier folder first.\n\nRight-click the zip, choose Extract All, move the Pier folder somewhere permanent (for example C:\\Tools), then run pier.exe from there.");
            return;
        }

        let class = wide(CLASS);
        let running = FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()).unwrap_or_default();

        // `pier.exe --quit` closes the running Pier.
        if std::env::args().any(|a| a == "--quit") {
            if !running.is_invalid() {
                let _ = PostMessageW(running, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return;
        }

        let mutex_name = wide("Local\\PierDock.SingleInstance");
        let mut _mutex = CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr()));
        let mut taken = GetLastError() == ERROR_ALREADY_EXISTS;
        // Just updated: the old version may still be exiting (0.1.0's updater only waited for its
        // window to go), so give it up to 5 s to let go of the lock.
        let mut tries = if args.iter().any(|a| a == "--updated") { 50 } else { 0 };
        while taken && tries > 0 {
            if let Ok(h) = _mutex {
                let _ = CloseHandle(h);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            _mutex = CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr()));
            taken = GetLastError() == ERROR_ALREADY_EXISTS;
            tries -= 1;
        }
        if taken {
            // Starting Pier again (Start menu, desktop) shows the button if hidden, and opens Settings.
            if !running.is_invalid() {
                let _ = PostMessageW(running, WM_APP_SHOW, WPARAM(0), LPARAM(0));
            }
            if !args.iter().any(|a| a == "--updated") {
                settings::run(None);
            }
            return;
        }

        restore_taskbar_once();
        system::fix_moved_autostart();

        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: PCWSTR(class.as_ptr()),
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let title = wide("Pier");
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            1,
            1,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        ) else {
            message_box("Pier couldn't create its window.");
            return;
        };
        label::create(hinst);
        stack::create(hinst);

        let (cfg, err) = config::load();
        if err.is_some() {
            system::open_settings(Some("error"));
        }
        let state = config::load_state();
        let first_run = !state.hint_shown;
        let app = App {
            hwnd,
            cfg_mtime: config::modified_time(),
            cfg: Config::default(),
            state,
            dpi: GetDpiForWindow(hwnd).max(96),
            mode: Mode::Idle,
            bx: 0.0,
            by: 0.0,
            glide: None,
            alpha: 1.0,
            alpha_target: 1.0,
            tracking: false,
            hovering: false,
            win: RECT::default(),
            pixmap: Pixmap::new(1, 1).expect("pixmap"),
            dib: None,
            levels: Vec::new(),
            entries: Vec::new(),
            geo: None,
            selected: None,
            prev_fg: HWND::default(),
            icon_cache: HashMap::new(),
            exe_cache: HashMap::new(),
            wins: Vec::new(),
            own_pid: GetCurrentProcessId(),
            trash_full: false,
            downloads_dir: String::new(),
            hidden_fullscreen: false,
            hidden_user: false,
            anim_on: false,
            update_running: false,
        };
        APP.with(|a| *a.borrow_mut() = Some(app));
        with_app(|a| a.apply_config(cfg));

        let shellhook = RegisterWindowMessageW(PCWSTR(wide("SHELLHOOK").as_ptr()));
        SHELLHOOK.with(|s| s.set(shellhook));
        let _ = RegisterShellHookWindow(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, REFRESH_TIMER, 1500, None);
        SetTimer(hwnd, UPDATE_TIMER, 60 * 1000, None);
        if !update::cleanup_old() {
            // The old version may still be closing; try again shortly.
            SetTimer(hwnd, CLEANUP_TIMER, 10 * 1000, None);
        }
        let just_updated = args.iter().any(|a| a == "--updated");

        with_app(|a| {
            if just_updated {
                let (hx, _) = a.hub();
                let top = a.by - 6.0 * a.k();
                label::show(&format!("Pier updated to {}", update::VERSION), hx as i32, top as i32, a.dpi);
                SetTimer(hwnd, HINT_TIMER, 5000, None);
            } else if first_run {
                let (hx, _) = a.hub();
                let top = a.by - 6.0 * a.k();
                label::show("Press and drag toward an item, or just click", hx as i32, top as i32, a.dpi);
                SetTimer(hwnd, HINT_TIMER, 8000, None);
                a.state.hint_shown = true;
                config::save_state(&a.state);
            }
            a.schedule_fade();
        });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = DeregisterShellHookWindow(hwnd);
    }
}
