//! Downloads, Mac style: the newest files fan out in an arc beside the button.
//!
//! Each file is a tile (thumbnail with a type badge) and a label (name, then size and age).
//! Click to open, right-click for more, drag a file out into another app. The last row opens
//! the folder in your file manager.

use crate::layered::{self, Align, Dib};
use crate::util::{FileOp, WM_MOUSELEAVE, file_op, file_stem, hi_word, lo_word, open_folder, shell_open, show_in_folder, wide};
use std::cell::RefCell;
use std::os::windows::fs::MetadataExt;
use std::time::{Instant, SystemTime};
use tiny_skia::{Color, FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{DeleteObject, HFONT, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, GetMonitorInfoW, MonitorFromPoint};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, IDropSource};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE};
use windows::Win32::UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

pub struct OpenRequest {
    pub dir: String,
    pub max: usize,
    pub file_manager: Option<String>,
    /// Screen rectangle of the button; the fan opens beside it, toward the middle of the screen.
    pub anchor: RECT,
    pub dpi: u32,
}

const ANIM_TIMER: usize = 1;
const ANIM_MS: f32 = 230.0;
/// More rows than this stop looking like a fan; the last row opens the whole folder.
const MAX_FILES: usize = 12;

// ----- layout (pure, so it can be tested) ---------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    fn union(&self, o: &R) -> R {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        R { x, y, w: (self.x + self.w).max(o.x + o.w) - x, h: (self.y + self.h).max(o.y + o.h) - y }
    }
}

pub struct Sizes {
    pub tile: f32,
    pub step: f32,
    pub gap: f32,
    pub pill_h: f32,
    pub pill_gap: f32,
}

impl Sizes {
    pub fn new(k: f32) -> Self {
        Self { tile: 42.0 * k, step: 48.0 * k, gap: 12.0 * k, pill_h: 34.0 * k, pill_gap: 6.0 * k }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub tile: Option<R>,
    pub pill: R,
}

/// How many rows fit between the top and bottom of the work area.
pub fn rows_that_fit(s: &Sizes, wa: R) -> usize {
    ((wa.h - s.step * 0.5) / s.step).floor().max(1.0) as usize
}

/// Places rows in a column beside `anchor`, rising from it and kept on screen.
/// `pill_w[i]` is the label width of row `i`; `tile[i]` says whether the row has a tile.
pub fn layout(s: &Sizes, anchor: R, wa: R, pill_w: &[f32], tile: &[bool]) -> (Vec<Row>, bool) {
    let n = pill_w.len();
    let to_left = anchor.x + anchor.w / 2.0 > wa.x + wa.w / 2.0;
    let total = n as f32 * s.step;
    let cy = anchor.y + anchor.h / 2.0;
    // The last row (the folder link) sits level with the button and the rest rise above it,
    // like a Mac stack; near the top of the screen the whole fan slides down to fit.
    let top = (cy + s.step / 2.0 - total).clamp(wa.y + 8.0, (wa.y + wa.h - total - 8.0).max(wa.y));
    let rows = (0..n)
        .map(|i| {
            let yc = top + s.step * (i as f32 + 0.5);
            // One straight column: tiles line up beside the button, labels line up against the tiles.
            let off = s.gap;
            let tile_x = if to_left { anchor.x - off - s.tile } else { anchor.x + anchor.w + off };
            let t_r = R { x: tile_x, y: yc - s.tile / 2.0, w: s.tile, h: s.tile };
            let pill_x = if to_left { tile_x - s.pill_gap - pill_w[i] } else { tile_x + s.tile + s.pill_gap };
            let pill = R { x: pill_x, y: yc - s.pill_h / 2.0, w: pill_w[i], h: s.pill_h };
            Row { tile: tile[i].then_some(t_r), pill }
        })
        .collect();
    (rows, to_left)
}

// ----- file details ---------------------------------------------------------------------------

pub fn format_size(bytes: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < U.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else if v < 10.0 {
        format!("{v:.1} {}", U[u])
    } else {
        format!("{v:.0} {}", U[u])
    }
}

pub fn format_age(secs: u64) -> String {
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86_400 => format!("{}h ago", secs / 3600),
        86_400..604_800 => format!("{}d ago", secs / 86_400),
        _ => format!("{}w ago", secs / 604_800),
    }
}

/// Short type label and badge colour for a file extension.
pub fn badge(ext: &str) -> Option<(String, (u8, u8, u8))> {
    let e = ext.to_ascii_lowercase();
    if e.is_empty() {
        return None;
    }
    let colour = match e.as_str() {
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "zst" | "cab" | "iso" => (214, 140, 34),
        "exe" | "msi" | "msix" | "appx" | "bat" | "cmd" | "ps1" | "jar" | "apk" => (126, 94, 226),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "heic" | "avif" | "tif" | "tiff" => (46, 160, 90),
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" => (214, 70, 70),
        "mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac" | "opus" => (205, 80, 130),
        "pdf" | "doc" | "docx" | "txt" | "md" | "rtf" | "odt" | "xls" | "xlsx" | "csv" | "ppt" | "pptx" | "epub" => {
            (52, 120, 216)
        }
        _ => (104, 104, 116),
    };
    let label = match e.as_str() {
        "jpeg" => "JPG".to_string(),
        _ => e.chars().take(4).collect::<String>().to_ascii_uppercase(),
    };
    Some((label, colour))
}

// ----- the window ---------------------------------------------------------------------------

enum Kind {
    File(String),
    Folder,
    Empty,
}

struct Item {
    kind: Kind,
    thumb: Option<Pixmap>,
    name: Option<Pixmap>,
    name_hover: Option<Pixmap>,
    meta: Option<Pixmap>,
    badge: Option<Pixmap>,
}

struct Fonts {
    name: HFONT,
    meta: HFONT,
    badge: HFONT,
    dpi: u32,
}

impl Fonts {
    fn new(dpi: u32) -> Self {
        Self { name: layered::font(dpi, 9.0, false), meta: layered::font(dpi, 8.0, false), badge: layered::font(dpi, 6.5, true), dpi }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.name);
            let _ = DeleteObject(self.meta);
            let _ = DeleteObject(self.badge);
        }
    }
}

struct Fan {
    hwnd: HWND,
    items: Vec<Item>,
    rows: Vec<Row>,
    /// Window position on screen; rows are relative to it.
    origin: (f32, f32),
    pixmap: Pixmap,
    dib: Option<Dib>,
    hover: Option<usize>,
    press: Option<(usize, i32, i32)>,
    tracking: bool,
    opened: Instant,
    anchor: RECT,
    to_left: bool,
    dir: String,
    max: usize,
    file_manager: Option<String>,
    fonts: Option<Fonts>,
    k: f32,
    open: bool,
    closed_at: u32,
}

thread_local! {
    static FAN: RefCell<Option<Fan>> = const { RefCell::new(None) };
}

fn with_fan<T>(f: impl FnOnce(&mut Fan) -> T) -> Option<T> {
    FAN.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn work_area(pt: POINT) -> RECT {
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        mi.rcWork
    }
}

fn r_of(r: RECT) -> R {
    R { x: r.left as f32, y: r.top as f32, w: (r.right - r.left) as f32, h: (r.bottom - r.top) as f32 }
}

fn rounded(r: &R, rad: f32) -> Option<tiny_skia::Path> {
    let rad = rad.min(r.w / 2.0).min(r.h / 2.0);
    let k = 0.552_284_8 * rad;
    let (x, y, w, h) = (r.x, r.y, r.w, r.h);
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x + w - rad, y);
    pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
    pb.line_to(x + w, y + h - rad);
    pb.cubic_to(x + w, y + h - rad + k, x + w - rad + k, y + h, x + w - rad, y + h);
    pb.line_to(x + rad, y + h);
    pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
    pb.finish()
}

fn fill(pm: &mut Pixmap, r: &R, rad: f32, c: (u8, u8, u8, f32)) {
    if let Some(p) = rounded(r, rad) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(Color::from_rgba8(c.0, c.1, c.2, (c.3.clamp(0.0, 1.0) * 255.0) as u8));
        pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn outline(pm: &mut Pixmap, r: &R, rad: f32, c: (u8, u8, u8, f32)) {
    if let Some(p) = rounded(r, rad) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(Color::from_rgba8(c.0, c.1, c.2, (c.3.clamp(0.0, 1.0) * 255.0) as u8));
        pm.stroke_path(&p, &paint, &Stroke { width: 1.0, ..Default::default() }, Transform::identity(), None);
    }
}

fn blit(pm: &mut Pixmap, img: &Pixmap, x: f32, y: f32, scale: f32, opacity: f32) {
    let t = Transform::from_row(scale, 0.0, 0.0, scale, x, y);
    let paint = PixmapPaint { opacity: opacity.clamp(0.0, 1.0), quality: FilterQuality::Bilinear, ..Default::default() };
    pm.draw_pixmap(0, 0, img.as_ref(), &paint, t, None);
}

fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

const NAME_RGB: (u8, u8, u8) = (242, 242, 247);
const META_RGB: (u8, u8, u8) = (160, 160, 172);
const LINK_RGB: (u8, u8, u8) = (120, 175, 255);
const LINK_HOVER_RGB: (u8, u8, u8) = (170, 205, 255);

impl Fan {
    fn footer_text(&self) -> String {
        match self.file_manager.as_deref().filter(|f| !f.trim().is_empty()) {
            Some(fm) => {
                let mut name = file_stem(fm);
                if let Some(f) = name.get_mut(0..1) {
                    f.make_ascii_uppercase();
                }
                format!("Open in {name}  \u{203A}")
            }
            None => "Open in File Explorer  \u{203A}".to_string(),
        }
    }

    /// Reads the folder and builds every row: pictures, text and positions.
    fn load(&mut self) {
        self.items.clear();
        self.rows.clear();
        self.hover = None;
        self.press = None;
        let k = self.k;
        let s = Sizes::new(k);
        let wa = r_of(work_area(POINT { x: self.anchor.left, y: self.anchor.top }));
        let room = rows_that_fit(&s, wa).saturating_sub(1).max(1);

        let skip_ext = ["crdownload", "part", "partial", "download", "tmp", "opdownload"];
        let mut files: Vec<(SystemTime, u64, std::path::PathBuf)> = std::fs::read_dir(&self.dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter_map(|e| {
                        let md = e.metadata().ok()?;
                        if md.file_attributes() & 0x6 != 0 {
                            return None; // hidden or system
                        }
                        let p = e.path();
                        let ext = p.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                        if skip_ext.contains(&ext.as_str()) {
                            return None;
                        }
                        let t = md.created().or_else(|_| md.modified()).ok()?;
                        Some((t, if md.is_dir() { u64::MAX } else { md.len() }, p))
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by(|a, b| b.0.cmp(&a.0));
        files.truncate(self.max.min(room).min(MAX_FILES));
        // Oldest at the top, newest at the bottom next to the folder link.
        files.reverse();

        let thumb_px = (32.0 * k).round() as i32;
        let paths: Vec<String> = files.iter().map(|f| f.2.to_string_lossy().into_owned()).collect();
        // Made in a helper process, so Windows' thumbnail add-ons never load into Pier.
        let pictures = crate::thumbs::fetch(&paths, thumb_px);
        let Some(fonts) = &self.fonts else { return };
        let (pad, max_w, min_w) = (11.0 * k, 210.0 * k, 110.0 * k);
        let (name_h, meta_h) = ((16.0 * k) as i32, (13.0 * k) as i32);
        let right = self.to_left_guess();
        let align = move || if right { Align::Right } else { Align::Left };
        let now = SystemTime::now();

        let mut widths = Vec::new();
        let mut tiles = Vec::new();
        for ((t, len, p), pic) in files.iter().zip(pictures) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let age = now.duration_since(*t).map(|d| d.as_secs()).unwrap_or(0);
            let meta = if *len == u64::MAX { format!("Folder \u{00B7} {}", format_age(age)) } else { format!("{} \u{00B7} {}", format_size(*len), format_age(age)) };
            let w = (layered::measure(&name, fonts.name).0.max(layered::measure(&meta, fonts.meta).0) as f32 + pad * 2.0).clamp(min_w, max_w);
            let tw = (w - pad * 2.0) as i32;
            let ext = p.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            let badge = if *len == u64::MAX { None } else { badge(&ext) }.and_then(|(label, c)| {
                let (bw, _) = layered::measure(&label, fonts.badge);
                let (bw, bh) = (bw + (6.0 * k) as i32, (12.0 * k) as i32);
                let mut pm = Pixmap::new(bw as u32, bh as u32)?;
                fill(&mut pm, &R { x: 0.0, y: 0.0, w: bw as f32, h: bh as f32 }, 3.0 * k, (c.0, c.1, c.2, 1.0));
                let txt = layered::text(&label, fonts.badge, bw, bh, (255, 255, 255, 1.0), Align::Center)?;
                pm.draw_pixmap(0, 0, txt.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                Some(pm)
            });
            self.items.push(Item {
                kind: Kind::File(p.to_string_lossy().into_owned()),
                thumb: pic,
                name: layered::text(&name, fonts.name, tw, name_h, (NAME_RGB.0, NAME_RGB.1, NAME_RGB.2, 1.0), align()),
                name_hover: None,
                meta: layered::text(&meta, fonts.meta, tw, meta_h, (META_RGB.0, META_RGB.1, META_RGB.2, 1.0), align()),
                badge,
            });
            widths.push(w);
            tiles.push(true);
        }
        if self.items.is_empty() {
            let text = "No downloads yet";
            let w = (layered::measure(text, fonts.name).0 as f32 + pad * 2.0).clamp(min_w, max_w);
            self.items.push(Item {
                kind: Kind::Empty,
                thumb: None,
                name: layered::text(text, fonts.name, (w - pad * 2.0) as i32, s.pill_h as i32, (META_RGB.0, META_RGB.1, META_RGB.2, 1.0), align()),
                name_hover: None,
                meta: None,
                badge: None,
            });
            widths.push(w);
            tiles.push(false);
        }
        // Last row: open the whole folder.
        let text = self.footer_text();
        let w = (layered::measure(&text, fonts.name).0 as f32 + pad * 2.0).clamp(min_w, max_w);
        let tw = (w - pad * 2.0) as i32;
        let link = |c: (u8, u8, u8)| layered::text(&text, fonts.name, tw, s.pill_h as i32, (c.0, c.1, c.2, 1.0), align());
        // The file manager's own icon shows where the click goes (Explorer's when none is set).
        let fm_icon = self
            .file_manager
            .clone()
            .filter(|f| !f.trim().is_empty())
            .unwrap_or_else(|| r"C:\Windows\explorer.exe".to_string());
        let thumb = crate::icons::shell_image(&fm_icon, thumb_px, false);
        self.items.push(Item { kind: Kind::Folder, thumb, name: link(LINK_RGB), name_hover: link(LINK_HOVER_RGB), meta: None, badge: None });
        widths.push(w);
        tiles.push(true);

        let (rows, to_left) = layout(&s, r_of(self.anchor), wa, &widths, &tiles);
        self.to_left = to_left;
        // Size the window to hold every row, plus room for hover growth.
        let m = 6.0 * k;
        let all = rows.iter().fold(None::<R>, |acc, r| {
            let u = r.tile.map(|t| t.union(&r.pill)).unwrap_or(r.pill);
            Some(acc.map(|a| a.union(&u)).unwrap_or(u))
        });
        let Some(all) = all else { return };
        let (ox, oy) = ((all.x - m).floor(), (all.y - m).floor());
        self.origin = (ox, oy);
        self.rows = rows
            .into_iter()
            .map(|r| Row {
                tile: r.tile.map(|t| R { x: t.x - ox, y: t.y - oy, ..t }),
                pill: R { x: r.pill.x - ox, y: r.pill.y - oy, ..r.pill },
            })
            .collect();
        let (w, h) = ((all.w + m * 2.0).ceil() as u32, (all.h + m * 2.0).ceil() as u32);
        self.pixmap = Pixmap::new(w.max(1), h.max(1)).expect("pixmap");
    }

    fn to_left_guess(&self) -> bool {
        let wa = work_area(POINT { x: self.anchor.left, y: self.anchor.top });
        (self.anchor.left + self.anchor.right) / 2 > (wa.left + wa.right) / 2
    }

    fn progress(&self) -> f32 {
        self.opened.elapsed().as_secs_f32() * 1000.0 / ANIM_MS
    }

    fn render(&mut self) {
        let k = self.k;
        let p = self.progress();
        let hub = (
            (self.anchor.left + self.anchor.right) as f32 / 2.0 - self.origin.0,
            (self.anchor.top + self.anchor.bottom) as f32 / 2.0 - self.origin.1,
        );
        let pm = &mut self.pixmap;
        pm.fill(Color::TRANSPARENT);
        for (i, (row, item)) in self.rows.iter().zip(&self.items).enumerate() {
            // Rows spring out from the button one after another.
            let e = ease_out(p * 1.4 - i as f32 * 0.035);
            if e <= 0.0 {
                continue;
            }
            let on = self.hover == Some(i);
            let centre = row.tile.unwrap_or(row.pill);
            let (cx, cy) = (centre.x + centre.w / 2.0, centre.y + centre.h / 2.0);
            let (dx, dy) = ((hub.0 - cx) * (1.0 - e), (hub.1 - cy) * (1.0 - e));
            let mv = |r: &R| R { x: r.x + dx, y: r.y + dy, ..*r };

            let pill = mv(&row.pill);
            let bg = if on { (66, 66, 78, 0.94 * e) } else { (26, 26, 31, 0.86 * e) };
            fill(pm, &pill, pill.h / 2.0, bg);
            outline(pm, &pill, pill.h / 2.0, (255, 255, 255, 0.08 * e));
            let pad = 11.0 * k;
            let text_x = pill.x + pad;
            let link = matches!(item.kind, Kind::Folder | Kind::Empty);
            let name = if on { item.name_hover.as_ref().or(item.name.as_ref()) } else { item.name.as_ref() };
            if let Some(n) = name {
                let ny = if link { pill.y } else { pill.y + 3.0 * k };
                blit(pm, n, text_x, ny, 1.0, e);
            }
            if let Some(m) = &item.meta {
                blit(pm, m, text_x, pill.y + 3.0 * k + 16.0 * k, 1.0, e);
            }

            if let Some(t) = row.tile {
                let t = mv(&t);
                let grow = if on { 1.08 } else { 1.0 };
                let tr = R { x: t.x - t.w * (grow - 1.0) / 2.0, y: t.y - t.h * (grow - 1.0) / 2.0, w: t.w * grow, h: t.h * grow };
                fill(pm, &tr, 10.0 * k, if on { (72, 72, 86, 0.92 * e) } else { (26, 26, 31, 0.62 * e) });
                outline(pm, &tr, 10.0 * k, (255, 255, 255, 0.07 * e));
                if let Some(img) = &item.thumb {
                    let box_px = 32.0 * k * grow;
                    let sc = box_px / (img.width().max(img.height()).max(1) as f32);
                    let (iw, ih) = (img.width() as f32 * sc, img.height() as f32 * sc);
                    blit(pm, img, tr.x + (tr.w - iw) / 2.0, tr.y + (tr.h - ih) / 2.0, sc, e);
                }
                if let Some(b) = &item.badge {
                    let bx = tr.x + tr.w - b.width() as f32 + 3.0 * k;
                    let by = tr.y + tr.h - b.height() as f32 + 2.0 * k;
                    blit(pm, b, bx, by, 1.0, e);
                }
            }
        }
        layered::present(self.hwnd, &self.pixmap, &mut self.dib, self.origin.0 as i32, self.origin.1 as i32, 1.0);
        if p >= 1.6 {
            unsafe {
                let _ = KillTimer(self.hwnd, ANIM_TIMER);
            }
        }
    }

    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (x as f32, y as f32);
        self.rows.iter().position(|r| r.pill.contains(x, y) || r.tile.is_some_and(|t| t.contains(x, y)))
    }
}

pub fn create(hinst: HINSTANCE) -> HWND {
    unsafe {
        let class = wide("PierStack");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: PCWSTR(class.as_ptr()),
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_HAND).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            PCWSTR(class.as_ptr()),
            PCWSTR(wide("Downloads").as_ptr()),
            WS_POPUP,
            0,
            0,
            1,
            1,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        )
        .unwrap_or_default();
        FAN.with(|s| {
            *s.borrow_mut() = Some(Fan {
                hwnd,
                items: Vec::new(),
                rows: Vec::new(),
                origin: (0.0, 0.0),
                pixmap: Pixmap::new(1, 1).expect("pixmap"),
                dib: None,
                hover: None,
                press: None,
                tracking: false,
                opened: Instant::now(),
                anchor: RECT::default(),
                to_left: true,
                dir: String::new(),
                max: 20,
                file_manager: None,
                fonts: None,
                k: 1.0,
                open: false,
                closed_at: 0,
            })
        });
        hwnd
    }
}

#[allow(dead_code)]
pub fn is_open() -> bool {
    FAN.with(|s| s.try_borrow().ok().and_then(|g| g.as_ref().map(|st| st.open)).unwrap_or(false))
}

/// True if the fan closed itself a moment ago.
#[allow(dead_code)]
pub fn just_closed() -> bool {
    let now = unsafe { windows::Win32::System::SystemInformation::GetTickCount() };
    FAN.with(|s| s.try_borrow().ok().and_then(|g| g.as_ref().map(|st| now.wrapping_sub(st.closed_at) < 300)).unwrap_or(false))
}

pub fn hide() {
    let hwnd = with_fan(|f| {
        if !f.open {
            return None;
        }
        f.open = false;
        f.hover = None;
        f.press = None;
        // Let go of the pictures; the fan is rebuilt every time it opens.
        f.items.clear();
        f.rows.clear();
        f.pixmap = Pixmap::new(1, 1).expect("pixmap");
        f.dib = None;
        f.closed_at = unsafe { windows::Win32::System::SystemInformation::GetTickCount() };
        Some(f.hwnd)
    })
    .flatten();
    if let Some(h) = hwnd {
        unsafe {
            let _ = KillTimer(h, ANIM_TIMER);
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

pub fn open(req: OpenRequest) {
    let hwnd = with_fan(|f| {
        if f.fonts.as_ref().is_none_or(|ft| ft.dpi != req.dpi) {
            f.fonts = Some(Fonts::new(req.dpi));
        }
        f.k = req.dpi as f32 / 96.0;
        f.dir = req.dir;
        f.max = req.max;
        f.file_manager = req.file_manager;
        f.anchor = req.anchor;
        f.load();
        f.open = true;
        f.opened = Instant::now();
        f.render();
        f.hwnd
    });
    let Some(hwnd) = hwnd else { return };
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        SetTimer(hwnd, ANIM_TIMER, 15, None);
    }
}

fn row_kind(i: usize) -> Option<(Option<String>, bool)> {
    with_fan(|f| {
        f.items.get(i).map(|it| match &it.kind {
            Kind::File(p) => (Some(p.clone()), false),
            Kind::Folder => (None, true),
            Kind::Empty => (None, false),
        })
    })
    .flatten()
}

fn settings() -> (String, Option<String>) {
    with_fan(|f| (f.dir.clone(), f.file_manager.clone())).unwrap_or_default()
}

/// Drags a file out of the fan into another app (Explorer, a browser upload box, a chat...).
fn drag_out(hwnd: HWND, path: &str) {
    unsafe {
        let w = wide(path);
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None) else {
            crate::util::log("drag out: no shell item");
            return;
        };
        let Ok(data) = item.BindToHandler::<_, IDataObject>(None, &BHID_DataObject) else {
            crate::util::log("drag out: no data object");
            return;
        };
        let r = SHDoDragDrop(hwnd, &data, None::<&IDropSource>, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
        crate::util::log(&format!("drag out {path}: {r:?}"));
    }
    hide();
}

fn context_menu(hwnd: HWND, path: String) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, 1, PCWSTR(wide("Open").as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, 2, PCWSTR(wide("Show in folder").as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, 3, PCWSTR(wide("Move to Recycle Bin").as_ptr()));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, None).0;
        let _ = DestroyMenu(menu);
        let (_, fm) = settings();
        match cmd {
            1 => {
                hide();
                shell_open(&path, None);
            }
            2 => {
                hide();
                show_in_folder(&path, fm.as_deref());
            }
            3 => {
                file_op(hwnd, FileOp::Recycle, &[path]);
                with_fan(|f| {
                    f.load();
                    f.opened = Instant::now() - std::time::Duration::from_secs(5);
                    f.render();
                });
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER if wp.0 == ANIM_TIMER => {
                with_fan(|f| f.render());
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = (lo_word(lp.0), hi_word(lp.0));
                let drag = with_fan(|f| {
                    if !f.tracking {
                        let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                        let _ = TrackMouseEvent(&mut t);
                        f.tracking = true;
                    }
                    if let Some((i, px, py)) = f.press {
                        let (tx, ty) = (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG));
                        if wp.0 & 1 != 0 && ((x - px).abs() > tx || (y - py).abs() > ty) {
                            f.press = None;
                            if let Some(Item { kind: Kind::File(p), .. }) = f.items.get(i) {
                                return Some(p.clone());
                            }
                        }
                    }
                    let h = f.hit(x, y);
                    if h != f.hover {
                        f.hover = h;
                        f.render();
                    }
                    None
                })
                .flatten();
                if let Some(p) = drag {
                    drag_out(hwnd, &p);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with_fan(|f| {
                    f.tracking = false;
                    f.hover = None;
                    f.render();
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (lo_word(lp.0), hi_word(lp.0));
                with_fan(|f| f.press = f.hit(x, y).map(|i| (i, x, y)));
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (x, y) = (lo_word(lp.0), hi_word(lp.0));
                let hit = with_fan(|f| {
                    let pressed = f.press.take().map(|p| p.0);
                    let h = f.hit(x, y);
                    if h == pressed { h } else { None }
                })
                .flatten();
                match hit.and_then(row_kind) {
                    Some((Some(path), _)) => {
                        hide();
                        shell_open(&path, None);
                    }
                    Some((None, true)) => {
                        let (dir, fm) = settings();
                        hide();
                        open_folder(&dir, fm.as_deref());
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let (x, y) = (lo_word(lp.0), hi_word(lp.0));
                let hit = with_fan(|f| f.hit(x, y)).flatten();
                if let Some((Some(path), _)) = hit.and_then(row_kind) {
                    context_menu(hwnd, path);
                }
                LRESULT(0)
            }
            WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => {
                hide();
                LRESULT(0)
            }
            WM_ACTIVATE => {
                if (wp.0 & 0xffff) as u32 == WA_INACTIVE {
                    hide();
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                hide();
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wa() -> R {
        R { x: 0.0, y: 0.0, w: 1920.0, h: 1032.0 }
    }

    fn button(x: f32, y: f32) -> R {
        R { x, y, w: 48.0, h: 48.0 }
    }

    #[test]
    fn sizes_and_ages_read_well() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(48 * 1024 * 1024), "48 MB");
        assert_eq!(format_age(30), "just now");
        assert_eq!(format_age(5 * 60), "5m ago");
        assert_eq!(format_age(3 * 3600), "3h ago");
        assert_eq!(format_age(2 * 86_400), "2d ago");
        assert_eq!(format_age(15 * 86_400), "2w ago");
    }

    #[test]
    fn badges_by_type() {
        assert_eq!(badge("ZIP").unwrap().0, "ZIP");
        assert_eq!(badge("jpeg").unwrap().0, "JPG");
        assert_eq!(badge("torrent").unwrap().0, "TORR");
        assert_ne!(badge("zip").unwrap().1, badge("exe").unwrap().1);
        assert!(badge("").is_none());
    }

    #[test]
    fn fans_away_from_the_edge_and_stays_on_screen() {
        let s = Sizes::new(1.0);
        let widths = vec![180.0; 9];
        let tiles = vec![true; 9];
        let (rows, to_left) = layout(&s, button(1866.0, 492.0), wa(), &widths, &tiles);
        assert!(to_left);
        for r in &rows {
            assert!(r.pill.x + r.pill.w <= 1866.0 && r.tile.unwrap().x + s.tile <= 1866.0);
            assert!(r.pill.y >= 0.0 && r.pill.y + r.pill.h <= 1032.0);
        }
        let (rows, to_left) = layout(&s, button(6.0, 492.0), wa(), &widths, &tiles);
        assert!(!to_left);
        assert!(rows.iter().all(|r| r.tile.unwrap().x >= 54.0));
    }

    #[test]
    fn near_the_bottom_it_moves_up() {
        let s = Sizes::new(1.0);
        let widths = vec![180.0; 12];
        let (rows, _) = layout(&s, button(1866.0, 980.0), wa(), &widths, &vec![true; 12]);
        let last = rows.last().unwrap().pill;
        assert!(last.y + last.h <= 1032.0);
        // Rows never overlap.
        for w in rows.windows(2) {
            assert!(w[1].pill.y >= w[0].pill.y + w[0].pill.h);
        }
    }

    #[test]
    fn rises_from_the_button_in_a_straight_column() {
        let s = Sizes::new(1.0);
        let (rows, _) = layout(&s, button(1866.0, 700.0), wa(), &[150.0, 90.0, 200.0, 150.0], &[true; 4]);
        // The last row is level with the button.
        let last = rows[3].pill;
        assert!((last.y + last.h / 2.0 - 724.0).abs() < 1.0);
        // Tiles share one column and every label ends at the same place.
        assert!(rows.iter().all(|r| r.tile.unwrap().x == rows[0].tile.unwrap().x));
        assert!(rows.iter().all(|r| r.pill.x + r.pill.w == rows[0].pill.x + rows[0].pill.w));
    }
}
