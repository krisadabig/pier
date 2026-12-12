//! The settings window: `pier.exe --settings [page]`, its own short-lived process, so Pier's
//! button stays small. Every change is saved at once and Pier is told to reload.

mod apps;
mod dialogs;
mod menu;
mod pages;
mod theme;
mod ui;

use crate::config::{self, Config, State};
use crate::layered::Dib;
use crate::system::{self, SETTINGS_CLASS};
use crate::util::{hi_word, lo_word, wide};
use std::cell::RefCell;
use std::time::Instant;
use theme as t;
use tiny_skia::{Pixmap, PixmapPaint, Transform};
use ui::{F, Input, Mem, R, Ui, id2};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

const ANIM_TIMER: usize = 1;
const SAVE_TIMER: usize = 2;
const POLL_TIMER: usize = 3;
/// Another `--settings` asks this window to show a page (wparam: the page).
const WM_APP_PAGE: u32 = WM_APP + 10;
/// Background work (update check or install) has news.
pub const WM_APP_WORK: u32 = WM_APP + 11;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    General,
    Menu,
    Downloads,
    About,
}

const PAGES: [(Page, &str, &str); 4] = [
    (Page::General, "General", "\u{E713}"),
    (Page::Menu, "Menu", "\u{E8FD}"),
    (Page::Downloads, "Downloads", "\u{E896}"),
    (Page::About, "About", "\u{E946}"),
];

fn page_from(s: Option<&str>) -> Page {
    match s {
        Some("menu") => Page::Menu,
        Some("downloads") => Page::Downloads,
        Some("about") => Page::About,
        _ => Page::General,
    }
}

/// Something the page wants that opens a Windows dialog (run after the frame).
#[derive(Clone, Copy, Debug)]
pub enum Ask {
    AddFile,
    AddFolder,
    ItemPath(usize),
    ItemIcon(usize),
    DownloadsFolder,
    DownloadsIcon,
}

pub struct Toast {
    pub text: String,
    pub undo: bool,
    pub since: Instant,
}

/// Everything the pages read and change.
pub struct Data {
    pub hwnd: HWND,
    pub cfg: Config,
    pub state: State,
    /// The settings file couldn't be read: what went wrong.
    pub broken: Option<String>,
    pub autostart: bool,
    pub downloads_dir: String,
    pub icons: crate::art::IconCache,
    pub changed: bool,
    pub state_changed: bool,
    pub history: Vec<Config>,
    pub last_push: Option<Instant>,
    pub ask: Option<Ask>,
    pub toast: Option<Toast>,
    pub menu: menu::MenuState,
    pub about: pages::About,
    pub page: Page,
}

impl Data {
    /// Applies `f` as one undoable change.
    pub fn change(&mut self, f: impl FnOnce(&mut Data)) {
        let before = self.cfg.clone();
        f(self);
        if self.cfg != before {
            self.last_push = None;
            self.remember(before);
            self.changed = true;
            // A drag in progress points at a row number the change may have moved.
            self.menu.cancel_drag();
        }
    }

    /// Keeps the settings as they were before a change, for Undo.
    pub fn remember(&mut self, before: Config) {
        // Steady changes (dragging a slider) count as one step.
        if self.last_push.is_some_and(|t| t.elapsed().as_millis() < 800) {
            self.last_push = Some(Instant::now());
            return;
        }
        self.history.push(before);
        if self.history.len() > 50 {
            self.history.remove(0);
        }
        self.last_push = Some(Instant::now());
    }

    pub fn undo(&mut self) {
        if let Some(c) = self.history.pop() {
            self.cfg = c;
            self.changed = true;
            self.last_push = None;
            self.toast = None;
            self.menu.cancel_drag();
        }
    }

    pub fn toast(&mut self, text: String, undo: bool) {
        self.toast = Some(Toast { text, undo, since: Instant::now() });
    }

    pub fn icon(&mut self, path: &str, thumbnail: bool, px: i32) -> Option<Pixmap> {
        crate::art::cached_icon(&mut self.icons, path, thumbnail, px)
    }

    fn reload_from_disk(&mut self) {
        let text = std::fs::read_to_string(config::config_path()).unwrap_or_default();
        self.broken = if text.trim().is_empty() { None } else { config::parse(&text).err() };
        if self.broken.is_none() {
            self.cfg = config::load().0;
        }
        self.state = config::load_state();
        self.menu.cancel_drag();
        self.downloads_dir = self.cfg.downloads.path.clone().filter(|p| !p.trim().is_empty()).unwrap_or_else(system::downloads_folder);
    }
}

struct Win {
    hwnd: HWND,
    mem: Mem,
    input: Input,
    pm: Pixmap,
    content: Pixmap,
    dib: Option<Dib>,
    scroll: [f32; 4],
    content_h: f32,
    /// `content` holds the current page as last drawn (false after a resize cleared it).
    content_ok: bool,
    last: Instant,
    d: Data,
    cfg_mtime: Option<std::time::SystemTime>,
}

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Win) -> R) -> Option<R> {
    WIN.with(|w| {
        let mut g = w.try_borrow_mut().ok()?;
        g.as_mut().map(f)
    })
}

fn page_index(p: Page) -> usize {
    PAGES.iter().position(|x| x.0 == p).unwrap_or(0)
}

impl Win {
    fn k(&self) -> f32 {
        self.mem.k()
    }

    fn resize(&mut self) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let (w, h) = ((rc.right - rc.left).max(1) as u32, (rc.bottom - rc.top).max(1) as u32);
        if self.pm.width() != w || self.pm.height() != h {
            self.pm = Pixmap::new(w, h).expect("pixmap");
            let cw = (w as f32 - t::SIDEBAR_W * self.k()).max(1.0) as u32;
            self.content = Pixmap::new(cw, h).expect("pixmap");
            self.content_ok = false;
        }
    }

    /// Lays out and draws one frame, handling the input since the last one.
    fn frame(&mut self) {
        self.resize();
        let now = Instant::now();
        self.mem.dt = now.duration_since(self.last).as_secs_f32().min(0.1);
        self.last = now;
        self.mem.begin_frame();
        let k = self.k();
        let before = self.d.cfg.clone();
        let page_before = self.d.page;
        let modal = (self.d.menu.picker.is_some() && self.d.page == Page::Menu) || self.d.about.confirm.is_some();
        let base_input = if modal { Input::none() } else { self.input };
        self.mem.no_edits = modal;

        self.pm.fill(ui::color(t::WINDOW));
        let (w, h) = (self.pm.width() as f32, self.pm.height() as f32);
        let side_w = t::SIDEBAR_W * k;

        // Sidebar.
        {
            let mut ui = Ui { pm: &mut self.pm, mem: &mut self.mem, inp: base_input, ox: 0.0, oy: 0.0, scroll: 0.0, view: R::new(0.0, 0.0, side_w, h), x: 0.0, y: 0.0, w: side_w };
            ui.fill(R::new(0.0, 0.0, side_w, h), 0.0, t::SIDEBAR);
            let mut btn = Pixmap::new((28.0 * k) as u32, (28.0 * k) as u32).expect("pixmap");
            crate::pie::draw_button(&mut btn, 14.0 * k, 14.0 * k, 13.5 * k, false);
            ui.image(&btn, R::new(20.0 * k, 22.0 * k, 28.0 * k, 28.0 * k));
            ui.text(R::new(58.0 * k, 22.0 * k, 150.0 * k, 28.0 * k), "Pier Settings", F::Strong, t::TEXT, 0);
            let mut y = 76.0 * k;
            for (i, (p, name, glyph)) in PAGES.iter().enumerate() {
                let r = R::new(10.0 * k, y, side_w - 20.0 * k, t::NAV_H * k);
                let resp = ui.interact(id2("nav", i), r);
                let on = self.d.page == *p;
                let hov = ui.mem.anim(id2("navh", i), if resp.hovered || on { 1.0 } else { 0.0 }, t::FAST);
                ui.fill(r, 6.0 * k, (255, 255, 255, if on { 0.08 } else { 0.05 * hov }));
                if on {
                    ui.fill(R::new(r.x, r.cy() - 8.0 * k, 3.0 * k, 16.0 * k), 1.5 * k, t::ACCENT);
                }
                ui.text(R::new(r.x + 14.0 * k, r.y, 20.0 * k, r.h), glyph, F::Icon, if on { t::TEXT } else { t::MUTED }, 1);
                ui.text(R::new(r.x + 44.0 * k, r.y, r.w - 50.0 * k, r.h), name, F::Body, t::TEXT, 0);
                if resp.clicked && self.d.broken.is_none() && !self.d.about.removed {
                    self.d.page = *p;
                }
                y += (t::NAV_H + 4.0) * k;
            }
            ui.text(R::new(20.0 * k, h - 36.0 * k, side_w - 40.0 * k, 20.0 * k), &format!("Pier {}", crate::update::VERSION), F::Small, t::FAINT, 0);
        }

        // The page, in its own scrolling layer.
        let pi = page_index(self.d.page);
        let view = R::new(side_w, 0.0, w - side_w, h);
        if view.contains(self.input.mx, self.input.my) && !modal && self.input.wheel != 0.0 {
            self.scroll[pi] -= self.input.wheel * 56.0 * k;
        }
        self.scroll[pi] = self.scroll[pi].clamp(0.0, (self.content_h - h).max(0.0));
        // Under the add dialog the page can't change: keep its last picture.
        let redraw_page = !modal || !self.content_ok || self.d.page != page_before;
        if redraw_page {
            self.content.fill(tiny_skia::Color::TRANSPARENT);
            let col_w = (view.w - 2.0 * t::PAD * k).min(t::MAX_CONTENT_W * k);
            {
                let mut ui = Ui {
                    pm: &mut self.content,
                    mem: &mut self.mem,
                    inp: base_input,
                    ox: side_w,
                    oy: 0.0,
                    scroll: self.scroll[pi],
                    view,
                    x: t::PAD * k,
                    y: t::PAD * k,
                    w: col_w,
                };
                if let Some(err) = self.d.broken.clone() {
                    pages::broken(&mut ui, &mut self.d, &err);
                } else {
                    match self.d.page {
                        Page::General => pages::general(&mut ui, &mut self.d),
                        Page::Menu => menu::page(&mut ui, &mut self.d),
                        Page::Downloads => pages::downloads(&mut ui, &mut self.d),
                        Page::About => pages::about(&mut ui, &mut self.d),
                    }
                }
                self.content_h = ui.y + t::PAD * k;
            }
            self.content_ok = true;
        }
        self.pm.draw_pixmap(side_w as i32, 0, self.content.as_ref(), &PixmapPaint::default(), Transform::identity(), None);

        // On top: the add dialog, then the toast.
        let full = R::new(0.0, 0.0, w, h);
        if modal {
            self.mem.no_edits = false;
            let mut ui = Ui { pm: &mut self.pm, mem: &mut self.mem, inp: self.input, ox: 0.0, oy: 0.0, scroll: 0.0, view: full, x: 0.0, y: 0.0, w };
            if self.d.about.confirm.is_some() {
                pages::confirm(&mut ui, &mut self.d);
            } else {
                menu::picker(&mut ui, &mut self.d);
            }
        }
        if let Some(toast) = &self.d.toast {
            if toast.since.elapsed().as_secs_f32() > 6.0 {
                self.d.toast = None;
            } else {
                let (text, undo) = (toast.text.clone(), toast.undo);
                let mut ui = Ui { pm: &mut self.pm, mem: &mut self.mem, inp: self.input, ox: 0.0, oy: 0.0, scroll: 0.0, view: full, x: 0.0, y: 0.0, w };
                ui.mem.animating = true; // keep frames coming so it leaves on time
                let tw = ui.mem.text_w(&text, F::Body) + if undo { 90.0 * k } else { 32.0 * k };
                let r = R::new(side_w + (w - side_w - tw) / 2.0, h - 64.0 * k, tw, 40.0 * k);
                ui.fill(r, 8.0 * k, (52, 52, 58, 0.98));
                ui.stroke(r, 8.0 * k, 1.0, t::LINE);
                ui.text(R::new(r.x + 16.0 * k, r.y, r.w - 32.0 * k, r.h), &text, F::Body, t::TEXT, 0);
                if undo && ui.button(ui::id("toast-undo"), R::new(r.right() - 70.0 * k, r.y + 6.0 * k, 60.0 * k, 28.0 * k), "Undo", ui::Style::Ghost) {
                    self.d.undo();
                }
            }
        }

        self.mem.end_frame(&self.input);
        self.input.pressed = false;
        self.input.released = false;
        self.input.wheel = 0.0;

        if self.d.cfg != before {
            if !self.d.changed {
                // `changed` may already be set by undo, which must not be remembered.
                self.d.remember(before);
            }
            self.d.changed = true;
        }
        if self.d.changed {
            self.d.changed = false;
            unsafe {
                SetTimer(self.hwnd, SAVE_TIMER, 300, None);
            }
            self.mem.animating = true;
        }
        if self.d.state_changed {
            self.d.state_changed = false;
            let mut s = config::load_state();
            s.edge = self.d.state.edge;
            config::save_state(&s);
            system::tell_pier_to_reload();
        }
        if self.d.page != page_before {
            self.mem.animating = true;
        }
        let ms = now.elapsed().as_secs_f32() * 1000.0;
        if ms > 16.0 {
            crate::util::log(&format!("settings: slow frame, {ms:.1} ms"));
        }
        unsafe {
            if self.mem.animating {
                SetTimer(self.hwnd, ANIM_TIMER, 15, None);
            } else {
                let _ = KillTimer(self.hwnd, ANIM_TIMER);
            }
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn paint(&mut self) {
        let (w, h) = (self.pm.width() as i32, self.pm.height() as i32);
        if self.dib.as_ref().is_none_or(|d| d.w != w || d.h != h) {
            self.dib = Dib::new(w, h);
        }
        let Some(d) = self.dib.as_mut() else { return };
        for (o, s) in d.bytes().chunks_exact_mut(4).zip(self.pm.data().chunks_exact(4)) {
            o[0] = s[2];
            o[1] = s[1];
            o[2] = s[0];
            o[3] = 255;
        }
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            let _ = BitBlt(hdc, 0, 0, w, h, d.dc, 0, 0, SRCCOPY);
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    fn save(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, SAVE_TIMER);
        }
        // After "Remove Pier from this PC" a save would bring the settings back.
        if self.d.broken.is_some() || self.d.about.removed {
            return;
        }
        if config::save(&self.d.cfg).is_ok() {
            self.cfg_mtime = config::modified_time();
            system::tell_pier_to_reload();
        } else {
            self.d.toast("Couldn't save your settings".into(), false);
        }
        self.d.downloads_dir =
            self.d.cfg.downloads.path.clone().filter(|p| !p.trim().is_empty()).unwrap_or_else(system::downloads_folder);
    }

    /// The file changed outside this window (hand edit, or fixed after an error): read it again.
    fn poll(&mut self) {
        let m = config::modified_time();
        if m != self.cfg_mtime && !self.d.about.removed {
            self.cfg_mtime = m;
            let was_broken = self.d.broken.is_some();
            self.d.reload_from_disk();
            if was_broken && self.d.broken.is_none() {
                system::tell_pier_to_reload();
            }
            self.frame();
        }
    }
}

/// Runs a dialog the page asked for, outside the window's borrow (dialogs run their own loop).
fn run_ask(hwnd: HWND, ask: Ask) {
    const IMAGES: &[(&str, &str)] = &[("Icons and pictures", "*.ico;*.png;*.exe;*.lnk"), ("All files", "*.*")];
    const APPS: &[(&str, &str)] = &[("Apps and shortcuts", "*.exe;*.lnk;*.url;*.bat;*.cmd"), ("All files", "*.*")];
    let got = match ask {
        Ask::AddFile => dialogs::pick_file(hwnd, "Add an app or file to the menu", APPS),
        Ask::AddFolder => dialogs::pick_folder(hwnd, "Add a folder to the menu"),
        Ask::ItemPath(_) => dialogs::pick_file(hwnd, "Choose what this item opens", APPS),
        Ask::ItemIcon(_) | Ask::DownloadsIcon => dialogs::pick_file(hwnd, "Choose an icon", IMAGES),
        Ask::DownloadsFolder => dialogs::pick_folder(hwnd, "Choose the folder the fan shows"),
    };
    let Some(path) = got else { return };
    with(|w| {
        w.d.change(|d| match ask {
            Ask::AddFile | Ask::AddFolder => menu::add_paths(d, vec![path]),
            Ask::ItemPath(i) => menu::set_path(d, i, path),
            Ask::ItemIcon(i) => menu::set_icon(d, i, Some(path)),
            Ask::DownloadsFolder => d.cfg.downloads.path = Some(path),
            Ask::DownloadsIcon => d.cfg.downloads.icon = Some(path),
        });
        w.frame();
    });
}

fn mouse(lp: LPARAM) -> (f32, f32) {
    (lo_word(lp.0) as f32, hi_word(lp.0) as f32)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                if with(|w| w.paint()).is_none() {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SIZE => {
                with(|w| w.frame());
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = mouse(lp);
                with(|w| {
                    w.input.mx = x;
                    w.input.my = y;
                    let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut tme);
                    w.frame();
                });
                LRESULT(0)
            }
            crate::util::WM_MOUSELEAVE => {
                with(|w| {
                    if !w.input.down {
                        w.input.mx = -1e6;
                        w.input.my = -1e6;
                    }
                    w.frame();
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let _ = SetCapture(hwnd);
                let _ = SetFocus(hwnd);
                let (x, y) = mouse(lp);
                with(|w| {
                    w.input.mx = x;
                    w.input.my = y;
                    w.input.down = true;
                    w.input.pressed = true;
                    w.frame();
                });
                after_frame(hwnd);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                let (x, y) = mouse(lp);
                with(|w| {
                    w.input.mx = x;
                    w.input.my = y;
                    w.input.down = false;
                    w.input.released = true;
                    w.frame();
                });
                after_frame(hwnd);
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let notches = hi_word(wp.0 as isize) as f32 / 120.0;
                with(|w| {
                    w.input.wheel += notches;
                    w.frame();
                });
                LRESULT(0)
            }
            WM_SETCURSOR => {
                if lo_word(lp.0) == HTCLIENT as i32 && with(|w| w.mem.hand).unwrap_or(false) {
                    SetCursor(LoadCursorW(HINSTANCE::default(), IDC_HAND).unwrap_or_default());
                    return LRESULT(1);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_KEYDOWN => {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let key = VIRTUAL_KEY(wp.0 as u16);
                with(|w| {
                    if ctrl && key == VK_Z {
                        w.d.undo();
                    } else if key == VK_ESCAPE {
                        w.d.menu.picker = None;
                        w.d.about.confirm = None;
                    } else if key == VK_DELETE && w.d.page == Page::Menu {
                        w.d.change(menu::remove_selected);
                    }
                    w.frame();
                });
                LRESULT(0)
            }
            WM_COMMAND => {
                const EN_CHANGE: u32 = 0x0300;
                if (wp.0 >> 16) as u32 == EN_CHANGE {
                    with(|w| {
                        if w.mem.edit_changed((wp.0 & 0xffff) as u16) {
                            w.frame();
                        }
                    });
                }
                LRESULT(0)
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wp.0 as _);
                let (r, g, b) = t::FIELD_RGB;
                SetTextColor(hdc, COLORREF(0x00f6_f2f2));
                SetBkColor(hdc, COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16));
                LRESULT(EDIT_BRUSH.with(|b| b.0 as isize))
            }
            WM_DROPFILES => {
                let drop = HDROP(wp.0 as _);
                let n = DragQueryFileW(drop, u32::MAX, None);
                let mut paths = Vec::new();
                for i in 0..n {
                    let mut buf = vec![0u16; 1024];
                    let len = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                    paths.push(String::from_utf16_lossy(&buf[..len]));
                }
                DragFinish(drop);
                with(|w| {
                    if w.d.broken.is_none() {
                        w.d.page = Page::Menu;
                        w.d.menu.picker = None;
                        w.d.change(|d| menu::add_paths(d, paths));
                    }
                    w.frame();
                });
                LRESULT(0)
            }
            WM_TIMER => {
                match wp.0 {
                    ANIM_TIMER => {
                        with(|w| w.frame());
                    }
                    SAVE_TIMER => {
                        with(|w| w.save());
                    }
                    POLL_TIMER => {
                        with(|w| w.poll());
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_APP_PAGE => {
                with(|w| {
                    if w.d.broken.is_none() {
                        w.d.page = PAGES.get(wp.0).map_or(Page::General, |p| p.0);
                    }
                    w.frame();
                });
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
                LRESULT(0)
            }
            WM_APP_WORK => {
                let close = with(|w| {
                    let c = pages::work_done(&mut w.d);
                    w.frame();
                    c
                })
                .unwrap_or(false);
                if close {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let dpi = (wp.0 & 0xffff) as u32;
                with(|w| {
                    w.mem.set_dpi(dpi);
                    w.d.icons.clear();
                });
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, HWND::default(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                with(|w| w.frame());
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let k = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                let mmi = &mut *(lp.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize = POINT { x: (720.0 * k) as i32, y: (480.0 * k) as i32 };
                LRESULT(0)
            }
            WM_DESTROY => {
                with(|w| {
                    if w.d.changed || KillTimer(hwnd, SAVE_TIMER).is_ok() {
                        w.save();
                    }
                });
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Runs a dialog the last frame asked for.
fn after_frame(hwnd: HWND) {
    if let Some(Some(ask)) = with(|w| w.d.ask.take()) {
        // The mouse button is up by the time the dialog closes.
        with(|w| {
            w.input.down = false;
            w.mem.active = None;
        });
        run_ask(hwnd, ask);
    }
}

thread_local! {
    static EDIT_BRUSH: HBRUSH = {
        let (r, g, b) = t::FIELD_RGB;
        unsafe { CreateSolidBrush(COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)) }
    };
}

/// The window's icon: Pier's button, drawn at `px`.
fn button_icon(px: i32) -> HICON {
    let Some(mut pm) = Pixmap::new(px as u32, px as u32) else { return HICON::default() };
    let s = px as f32;
    crate::pie::draw_button(&mut pm, s / 2.0, s / 2.0, s / 2.0 - 0.5, false);
    let Some(mut dib) = Dib::new(px, px) else { return HICON::default() };
    for (o, p) in dib.bytes().chunks_exact_mut(4).zip(pm.data().chunks_exact(4)) {
        // Icons take straight (not premultiplied) colour.
        let a = p[3];
        let un = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 };
        o[0] = un(p[2]);
        o[1] = un(p[1]);
        o[2] = un(p[0]);
        o[3] = a;
    }
    unsafe {
        let mask = CreateBitmap(px, px, 1, 1, None);
        let ii = ICONINFO { fIcon: TRUE, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: dib_bitmap(&dib) };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(mask);
        icon
    }
}

fn dib_bitmap(d: &Dib) -> HBITMAP {
    unsafe { HBITMAP(GetCurrentObject(d.dc, OBJ_BITMAP).0) }
}

pub fn run(page: Option<&str>) {
    unsafe {
        let page = page_from(page);
        // One settings window: a second request brings the first one forward at the page asked for.
        let mutex = wide("Local\\PierDock.Settings");
        let _mutex = CreateMutexW(None, false, PCWSTR(mutex.as_ptr()));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Some(h) = system::find_window(SETTINGS_CLASS) {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = PostMessageW(h, WM_APP_PAGE, WPARAM(page_index(page)), LPARAM(0));
            }
            return;
        }

        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = wide(SETTINGS_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: PCWSTR(class.as_ptr()),
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let title = wide("Pier Settings");
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            100,
            100,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        ) else {
            return;
        };

        // Dark title bar in the window's own colour (Windows 11; ignored elsewhere).
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(20), &dark as *const _ as *const _, 4);
        let (r, g, b) = t::WINDOW_RGB;
        let caption = COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16);
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(35), &caption as *const _ as *const _, 4);

        let dpi = GetDpiForWindow(hwnd).max(96);
        let k = dpi as f32 / 96.0;
        // Centred on the screen with the mouse.
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let mon = MonitorFromPoint(cur, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let wa = mi.rcWork;
        let (ww, wh) = (((t::WIN_W * k) as i32).min(wa.right - wa.left), ((t::WIN_H * k) as i32).min(wa.bottom - wa.top));
        let _ = SetWindowPos(hwnd, HWND::default(), wa.left + (wa.right - wa.left - ww) / 2, wa.top + (wa.bottom - wa.top - wh) / 2, ww, wh, SWP_NOZORDER);
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(button_icon((32.0 * k) as i32).0 as isize));
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(button_icon((16.0 * k) as i32).0 as isize));
        DragAcceptFiles(hwnd, true);

        let mut d = Data {
            hwnd,
            cfg: Config::default(),
            state: State::default(),
            broken: None,
            autostart: system::autostart_enabled(),
            downloads_dir: String::new(),
            icons: Default::default(),
            changed: false,
            state_changed: false,
            history: Vec::new(),
            last_push: None,
            ask: None,
            toast: None,
            menu: menu::MenuState::default(),
            about: pages::About::default(),
            page,
        };
        d.reload_from_disk();
        let win = Win {
            hwnd,
            mem: Mem::new(hwnd, dpi),
            input: Input::none(),
            pm: Pixmap::new(1, 1).expect("pixmap"),
            content: Pixmap::new(1, 1).expect("pixmap"),
            dib: None,
            scroll: [0.0; 4],
            content_h: 0.0,
            content_ok: false,
            last: Instant::now(),
            d,
            cfg_mtime: config::modified_time(),
        };
        WIN.with(|w| *w.borrow_mut() = Some(win));
        with(|w| w.frame());
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        SetTimer(hwnd, POLL_TIMER, 1000, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
