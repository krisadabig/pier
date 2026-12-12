//! How menu items look (name and icon), shared by the pie and the settings window's previews.

use crate::config::{Action, Config, MenuItem};
use crate::{icons, pie};
use std::collections::HashMap;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

pub type IconCache = HashMap<String, Option<Pixmap>>;

fn icon_key(path: &str, thumbnail: bool, px: i32) -> String {
    format!("{thumbnail}|{px}|{path}")
}

/// True when `cached_icon` would answer at once, without asking Windows.
pub fn has_icon(cache: &IconCache, path: &str, thumbnail: bool, px: i32) -> bool {
    cache.contains_key(&icon_key(path, thumbnail, px))
}

/// Icon of a file, folder or app at `px`, remembered in `cache`.
pub fn cached_icon(cache: &mut IconCache, path: &str, thumbnail: bool, px: i32) -> Option<Pixmap> {
    let key = icon_key(path, thumbnail, px);
    if let Some(v) = cache.get(&key) {
        return v.clone();
    }
    let t = std::time::Instant::now();
    let pm = icons::shell_image(path, px, thumbnail);
    let ms = t.elapsed().as_secs_f32() * 1000.0;
    if ms > 20.0 {
        crate::util::log(&format!("slow icon, {ms:.0} ms: {path}"));
    }
    cache.insert(key, pm.clone());
    pm
}

/// The name and icon a menu item shows.
pub fn item_look(
    item: &MenuItem,
    cfg: &Config,
    downloads_dir: &str,
    trash_full: bool,
    px: i32,
    cache: &mut IconCache,
) -> (String, Option<Pixmap>) {
    let custom = item.icon.clone().filter(|c| !c.trim().is_empty());
    let icon = match &item.action {
        Action::Open { path, .. } => match &custom {
            Some(c) => cached_icon(cache, c, true, px),
            None => cached_icon(cache, path, false, px),
        },
        Action::Start => start_icon(px),
        Action::Downloads => match custom.or_else(|| cfg.downloads.icon.clone().filter(|c| !c.trim().is_empty())) {
            Some(c) => cached_icon(cache, &c, true, px),
            None => cached_icon(cache, downloads_dir, false, px),
        },
        Action::RecycleBin => icons::trash_icon(trash_full, px),
        Action::Submenu { .. } => match &custom {
            Some(c) => cached_icon(cache, c, true, px),
            None => pie::more_icon(px),
        },
    };
    (item_name(item), icon)
}

/// The name a menu item shows: its own, or one from what it opens. Loads no icons.
pub fn item_name(item: &MenuItem) -> String {
    if let Some(n) = &item.name {
        return n.clone();
    }
    match &item.action {
        Action::Open { path, .. } => icons::display_name(path),
        Action::Start => "Start".into(),
        Action::Downloads => "Downloads".into(),
        Action::RecycleBin => "Recycle Bin".into(),
        Action::Submenu { .. } if item.icon.as_deref().is_some_and(|c| !c.trim().is_empty()) => "Group".into(),
        Action::Submenu { .. } => "More".into(),
    }
}

/// Splits a menu level so it fits one fan: the rest goes into a "More…" slice.
pub fn fit_level(items: &[MenuItem]) -> Vec<MenuItem> {
    if items.len() <= pie::FAN_MAX {
        return items.to_vec();
    }
    let mut v = items[..pie::FAN_MAX - 1].to_vec();
    let mut more = MenuItem::new(Action::Submenu { items: items[pie::FAN_MAX - 1..].to_vec() });
    more.name = Some("More".into());
    v.push(more);
    v
}

pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// A generic app-grid icon for the Start item.
pub fn start_icon(px: i32) -> Option<Pixmap> {
    use tiny_skia::{GradientStop, LinearGradient, Point, SpreadMode};
    let s = px as f32;
    let mut pm = Pixmap::new(px as u32, px as u32)?;
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    let bg = rounded_rect(s * 0.06, s * 0.06, s * 0.88, s * 0.88, s * 0.22)?;
    paint.shader = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(0.0, s),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(96, 156, 255, 255)),
            GradientStop::new(1.0, Color::from_rgba8(38, 92, 222, 255)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    pm.fill_path(&bg, &paint, FillRule::Winding, Transform::identity(), None);
    paint.set_color_rgba8(255, 255, 255, 240);
    let (cell, gap) = (s * 0.15, s * 0.075);
    let start = (s - (cell * 3.0 + gap * 2.0)) / 2.0;
    for r in 0..3 {
        for c in 0..3 {
            let p = rounded_rect(start + c as f32 * (cell + gap), start + r as f32 * (cell + gap), cell, cell, cell * 0.3)?;
            pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }
    Some(pm)
}
