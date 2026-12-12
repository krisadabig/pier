//! The Menu page: the pie's items, in order, with a live preview of the pie.

use super::apps::{self, App};
use super::theme as t;
use super::ui::{F, Input, R, Style, Ui, id, id2};
use super::{Ask, Data};
use crate::config::{Action, Config, Edge, MenuItem};
use crate::{art, icons, pie};
use tiny_skia::Pixmap;

#[derive(Default)]
pub struct MenuState {
    /// The group being edited: indexes from the top menu down.
    pub path: Vec<usize>,
    pub selected: Option<usize>,
    drag: Option<Drag>,
    pub picker: Option<Picker>,
    /// The drawn pie preview and what it was drawn from; redrawn only when that changes.
    preview: Option<(String, Pixmap)>,
}

impl MenuState {
    /// Forgets a drag in progress: the row it started on may have moved or gone.
    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }
}

struct Drag {
    from: usize,
    start_y: f32,
    moving: bool,
}

pub struct Picker {
    search: String,
    apps: Vec<App>,
    scroll: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Drop {
    Before(usize),
    Into(usize),
}

/// The list being edited (the top menu or a group inside it).
fn level<'a>(cfg: &'a mut Config, path: &[usize]) -> &'a mut Vec<MenuItem> {
    let mut v = cfg.menu.get_or_insert_with(Vec::new);
    for &i in path {
        if !matches!(v.get(i).map(|m| &m.action), Some(Action::Submenu { .. })) {
            break;
        }
        v = match &mut v[i].action {
            Action::Submenu { items } => items,
            _ => unreachable!(),
        };
    }
    v
}

/// Drops path steps that no longer lead to a group (after a delete or undo).
fn valid_path(cfg: &Config, path: &[usize]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut v = cfg.menu();
    for &i in path {
        match v.get(i).map(|m| &m.action) {
            Some(Action::Submenu { items }) => {
                out.push(i);
                v = items;
            }
            _ => break,
        }
    }
    out
}

fn name_of(d: &mut Data, item: &MenuItem) -> String {
    art::item_look(item, &d.cfg, &d.downloads_dir.clone(), false, 1, &mut Default::default()).0
}

fn detail_of(item: &MenuItem) -> String {
    match &item.action {
        Action::Open { path, .. } => path.clone(),
        Action::Start => "Opens the Start menu".into(),
        Action::Downloads => "Fans out your newest downloads".into(),
        Action::RecycleBin => "Opens the Recycle Bin".into(),
        Action::Submenu { items } => format!("Group · {} item{}", items.len(), if items.len() == 1 { "" } else { "s" }),
    }
}

pub fn add_paths(d: &mut Data, paths: Vec<String>) {
    let path = d.menu.path.clone();
    let lv = level(&mut d.cfg, &path);
    let n = paths.len();
    let mut last = String::new();
    for p in paths {
        last = icons::display_name(&p);
        lv.push(MenuItem::new(Action::Open { path: p, args: None }));
    }
    d.menu.selected = Some(lv.len() - 1);
    d.toast(if n == 1 { format!("Added {last}") } else { format!("Added {n} items") }, true);
}

fn add_item(d: &mut Data, item: MenuItem) {
    let path = d.menu.path.clone();
    let lv = level(&mut d.cfg, &path);
    lv.push(item);
    d.menu.selected = Some(lv.len() - 1);
}

pub fn set_path(d: &mut Data, i: usize, new: String) {
    let path = d.menu.path.clone();
    if let Some(MenuItem { action: Action::Open { path: p, .. }, .. }) = level(&mut d.cfg, &path).get_mut(i) {
        *p = new;
    }
}

pub fn set_icon(d: &mut Data, i: usize, icon: Option<String>) {
    let path = d.menu.path.clone();
    if let Some(item) = level(&mut d.cfg, &path).get_mut(i) {
        item.icon = icon;
    }
}

pub fn remove_selected(d: &mut Data) {
    let Some(i) = d.menu.selected else { return };
    remove(d, i);
}

fn remove(d: &mut Data, i: usize) {
    let path = d.menu.path.clone();
    let lv = level(&mut d.cfg, &path);
    if i >= lv.len() {
        return;
    }
    let item = lv.remove(i);
    let n = lv.len();
    d.menu.selected = if n == 0 { None } else { Some(i.min(n - 1)) };
    let name = name_of(d, &item);
    d.toast(format!("Removed {name}"), true);
}

/// Moves item `from` to `to` in the same list; `Into(g)` puts it at the end of group `g`.
fn apply_drop(lv: &mut Vec<MenuItem>, from: usize, drop: Drop) -> Option<usize> {
    match drop {
        Drop::Before(to) => {
            if to == from || to == from + 1 || from >= lv.len() {
                return Some(from);
            }
            let item = lv.remove(from);
            let to = if to > from { to - 1 } else { to };
            lv.insert(to.min(lv.len()), item);
            Some(to)
        }
        Drop::Into(g) => {
            if g == from || from >= lv.len() || !matches!(lv.get(g).map(|m| &m.action), Some(Action::Submenu { .. })) {
                return Some(from);
            }
            let item = lv.remove(from);
            let g = if g > from { g - 1 } else { g };
            if let Action::Submenu { items } = &mut lv[g].action {
                items.push(item);
            }
            Some(g)
        }
    }
}

// ----- the page -------------------------------------------------------------------------------

pub fn page(ui: &mut Ui, d: &mut Data) {
    let k = ui.k();
    d.menu.path = valid_path(&d.cfg, &d.menu.path);
    let path = d.menu.path.clone();
    let items = level(&mut d.cfg, &path).clone();
    if d.menu.selected.is_some_and(|s| s >= items.len()) {
        d.menu.selected = None;
    }

    ui.title("Menu");
    ui.note("Hold the button and flick toward an item, or click it and click an item. Up to 6 fit in one fan; the rest go into a More slice.");
    preview(ui, d, &items);

    // Where we are, and the toolbar.
    let bar = R::new(ui.x, ui.y, ui.w, t::CONTROL_H * k);
    let mut x = bar.x;
    if !path.is_empty() {
        let w = ui.button_w("‹  Back");
        if ui.button(id("back"), R::new(x, bar.y, w, bar.h), "‹  Back", Style::Secondary) {
            d.menu.path.pop();
            d.menu.selected = path.last().copied();
            return;
        }
        x += w + 12.0 * k;
        let mut crumbs = vec!["Menu".to_string()];
        let mut v = d.cfg.menu().to_vec();
        for &i in &path {
            let it = v[i].clone();
            crumbs.push(name_of(d, &it));
            if let Action::Submenu { items } = it.action {
                v = items;
            }
        }
        ui.text(R::new(x, bar.y, 300.0 * k, bar.h), &crumbs.join("  ›  "), F::Strong, t::TEXT, 0);
    }
    let labels = ["+  Add…", "New group"];
    let ws: Vec<f32> = labels.iter().map(|l| ui.button_w(l)).collect();
    let mut bx = bar.right() - ws.iter().sum::<f32>() - 8.0 * k;
    if ui.button(id("add"), R::new(bx, bar.y, ws[0], bar.h), labels[0], Style::Primary) {
        d.menu.picker = Some(Picker { search: String::new(), apps: apps::list(), scroll: 0.0 });
    }
    bx += ws[0] + 8.0 * k;
    if path.len() < 3 && ui.button(id("group"), R::new(bx, bar.y, ws[1], bar.h), labels[1], Style::Secondary) {
        let mut g = MenuItem::new(Action::Submenu { items: Vec::new() });
        g.name = Some("New group".into());
        add_item(d, g);
    }
    ui.y += bar.h + 12.0 * k;
    // New group may have just added (and selected) an item: draw the list as it is now.
    let items = level(&mut d.cfg, &path).clone();

    if items.is_empty() {
        let r = ui.row(96.0);
        ui.card(id("empty"), r, false);
        ui.text(r, "Nothing here yet. Add an app, or drag files onto this window.", F::Body, t::MUTED, 1);
        return;
    }
    list(ui, d, &items, path.is_empty());
    ui.note("Drag items to reorder them, or onto a group to put them inside. Delete removes the selected item; Ctrl+Z undoes.");
}

fn preview(ui: &mut Ui, d: &mut Data, items: &[MenuItem]) {
    let k = ui.k();
    let r = ui.row(200.0);
    ui.card(id("pie-preview"), r, false);
    let fit = art::fit_level(items);
    if fit.is_empty() {
        return;
    }
    let sel = d.menu.selected.map(|s| s.min(pie::FAN_MAX - 1));
    let key = format!("{fit:?}|{sel:?}|{}|{k}|{}|{:?}|{}|{}", d.menu.path.len(), d.cfg.button.size, d.cfg.downloads.icon, d.downloads_dir, r.h);
    if d.menu.preview.as_ref().is_none_or(|(old, _)| *old != key) {
        let hub = d.cfg.button.size as f32 * k / 2.0;
        let g = pie::layout(fit.len(), Edge::Right, k, hub, 1e4, 1e4);
        let dl = d.downloads_dir.clone();
        let icons: Vec<Option<Pixmap>> = fit.iter().map(|it| art::item_look(it, &d.cfg, &dl, false, g.icon, &mut d.icons).1).collect();
        let views: Vec<pie::SliceView> = icons.iter().map(|i| pie::SliceView { icon: i.as_ref(), running: false }).collect();
        let side = g.side();
        let Some(mut pm) = Pixmap::new(side as u32, side as u32) else { return };
        pie::draw_pie(&mut pm, &g, &views, sel, Edge::Right, d.menu.path.len());
        // Scaled once here, so each frame only copies it.
        let s = ((r.h - 16.0 * k) / side as f32).min(1.0);
        let size = (side as f32 * s).round().max(1.0) as u32;
        let Some(mut small) = Pixmap::new(size, size) else { return };
        let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
        small.draw_pixmap(0, 0, pm.as_ref(), &paint, tiny_skia::Transform::from_scale(s, s), None);
        d.menu.preview = Some((key, small));
    }
    let Some((_, pm)) = &d.menu.preview else { return };
    // The fan opens to the left of the button: show its left half, hub near the right of the card.
    let size = pm.width() as f32;
    let hub_x = r.x + r.w * 0.62;
    ui.image(pm, R::new((hub_x - size / 2.0).round(), (r.cy() - size / 2.0).round(), size, size));
}

fn list(ui: &mut Ui, d: &mut Data, items: &[MenuItem], top: bool) {
    let k = ui.k();
    let row_h = 52.0 * k;
    let gap = t::GAP * k;
    let y0 = ui.y;
    let rows: Vec<R> = (0..items.len()).map(|i| R::new(ui.x, y0 + i as f32 * (row_h + gap), ui.w, row_h)).collect();
    // Space for the selected item's details, under it.
    let detail_h = selected_detail_h(items, d.menu.selected) * k;
    let shift = |i: usize, r: R| if d.menu.selected.is_some_and(|s| i > s) { R { y: r.y + detail_h + gap, ..r } } else { r };
    let rows: Vec<R> = rows.into_iter().enumerate().map(|(i, r)| shift(i, r)).collect();

    // Dragging.
    let mouse_y = ui.mouse().map(|m| m.1);
    if let Some(dr) = &mut d.menu.drag {
        if let Some(my) = mouse_y
            && (my - dr.start_y).abs() > 5.0 * k
        {
            dr.moving = true;
        }
    }
    let target = match (&d.menu.drag, mouse_y) {
        (Some(dr), Some(my)) if dr.moving => Some(drop_target(&rows, items, my, dr.from)),
        _ => None,
    };
    if !ui.inp.down
        && let Some(dr) = d.menu.drag.take()
        && dr.moving
        && let Some(tg) = target
    {
        let path = d.menu.path.clone();
        let lv = level(&mut d.cfg, &path);
        d.menu.selected = apply_drop(lv, dr.from, tg);
    }

    let dl = d.downloads_dir.clone();
    for (i, (item, r)) in items.iter().zip(&rows).enumerate() {
        let r = *r;
        let selected = d.menu.selected == Some(i);
        let dragging = d.menu.drag.as_ref().is_some_and(|dr| dr.moving && dr.from == i);
        let group = matches!(item.action, Action::Submenu { .. });

        // Buttons first, so a click on them isn't a click on the row.
        let bs = 30.0 * k;
        let mut bx = r.right() - 12.0 * k - bs;
        let mut clicked_button = false;
        let hovered_row = ui.hover(r);
        if hovered_row || selected {
            if icon_button(ui, id2("del", i), R::new(bx, r.cy() - bs / 2.0, bs, bs), "\u{E74D}") {
                remove(d, i);
                clicked_button = true;
            }
            bx -= bs + 2.0 * k;
            if i + 1 < items.len() && icon_button(ui, id2("down", i), R::new(bx, r.cy() - bs / 2.0, bs, bs), "\u{E70D}") {
                let path = d.menu.path.clone();
                level(&mut d.cfg, &path).swap(i, i + 1);
                d.menu.selected = Some(i + 1);
                clicked_button = true;
            }
            bx -= bs + 2.0 * k;
            if i > 0 && icon_button(ui, id2("up", i), R::new(bx, r.cy() - bs / 2.0, bs, bs), "\u{E70E}") {
                let path = d.menu.path.clone();
                level(&mut d.cfg, &path).swap(i, i - 1);
                d.menu.selected = Some(i - 1);
                clicked_button = true;
            }
            bx -= bs + 2.0 * k;
        }
        if group && icon_button(ui, id2("open", i), R::new(bx, r.cy() - bs / 2.0, bs, bs), "\u{E76C}") {
            d.menu.path.push(i);
            d.menu.selected = None;
            return;
        }

        let resp = ui.interact(id2("row", i), r);
        if resp.pressed && !clicked_button {
            d.menu.drag = Some(Drag { from: i, start_y: mouse_y.unwrap_or(0.0), moving: false });
        }
        if resp.clicked && target.is_none() && !clicked_button {
            d.menu.selected = if selected { None } else { Some(i) };
        }

        let into = target == Some(Drop::Into(i));
        let bg = if into {
            t::OK_BG
        } else if selected {
            (255, 255, 255, 0.09)
        } else {
            let a = ui.mem.anim(id2("rowh", i), if resp.hovered { 1.0 } else { 0.0 }, t::FAST);
            t::lerp(t::CARD, t::CARD_HOVER, a)
        };
        ui.fill(r, t::RADIUS * k, if dragging { t::alpha(bg, 0.4) } else { bg });
        if into {
            ui.stroke(r, t::RADIUS * k, 1.5 * k, t::ACCENT);
        }
        let fade = if dragging { 0.4 } else { 1.0 };
        ui.text(R::new(r.x + 8.0 * k, r.y, 20.0 * k, r.h), "\u{E76F}", F::IconSmall, t::alpha(t::FAINT, fade), 1);
        let (name, icon) = art::item_look(item, &d.cfg, &dl, false, (28.0 * k) as i32, &mut d.icons);
        if let Some(ic) = &icon {
            ui.image(ic, R::new(r.x + 34.0 * k, r.cy() - 14.0 * k, 28.0 * k, 28.0 * k));
        }
        let text_w = (bx - (r.x + 74.0 * k) - 8.0 * k).max(40.0 * k);
        let in_more = top && items.len() > pie::FAN_MAX && i >= pie::FAN_MAX - 1;
        ui.text(R::new(r.x + 74.0 * k, r.cy() - 19.0 * k, text_w, 20.0 * k), &name, F::Body, t::alpha(t::TEXT, fade), 0);
        let detail = if in_more { format!("In More  ·  {}", detail_of(item)) } else { detail_of(item) };
        ui.text(R::new(r.x + 74.0 * k, r.cy() + 1.0 * k, text_w, 18.0 * k), &detail, F::Small, t::alpha(t::MUTED, fade), 0);

        if selected && !dragging {
            let dr = R::new(r.x, r.bottom() + gap, r.w, detail_h);
            details(ui, d, i, item, dr);
        }
    }

    // Where a dragged item will land.
    if let Some(Drop::Before(to)) = target {
        let y = if to < rows.len() { rows[to].y - gap / 2.0 } else { rows.last().map_or(y0, |r| r.bottom() + gap / 2.0) };
        ui.fill(R::new(ui.x, y - 1.5 * k, ui.w, 3.0 * k), 1.5 * k, t::ACCENT);
    }
    // The last item's details hang below its row: count them too.
    let details_end = d.menu.selected.filter(|s| *s + 1 == rows.len()).map_or(0.0, |s| rows[s].bottom() + gap + detail_h);
    ui.y = rows.last().map_or(y0, |r| r.bottom()).max(details_end) + gap + 8.0 * k;
}

fn drop_target(rows: &[R], items: &[MenuItem], my: f32, from: usize) -> Drop {
    for (i, r) in rows.iter().enumerate() {
        if my < r.bottom() {
            let group = matches!(items[i].action, Action::Submenu { .. });
            if group && i != from && my > r.y + r.h * 0.25 && my < r.bottom() - r.h * 0.25 {
                return Drop::Into(i);
            }
            return if my < r.cy() { Drop::Before(i) } else { Drop::Before(i + 1) };
        }
    }
    Drop::Before(rows.len())
}

fn icon_button(ui: &mut Ui, id: u64, r: R, glyph: &str) -> bool {
    let k = ui.k();
    let resp = ui.interact(id, r);
    if resp.hovered {
        ui.fill(r, 5.0 * k, (255, 255, 255, if resp.held { 0.06 } else { 0.10 }));
    }
    ui.text(r, glyph, F::IconSmall, if resp.hovered { t::TEXT } else { t::MUTED }, 1);
    resp.clicked
}

/// Height of the selected item's details; 0 when nothing (or nothing that exists) is selected.
fn selected_detail_h(items: &[MenuItem], selected: Option<usize>) -> f32 {
    selected.and_then(|s| items.get(s)).map_or(0.0, detail_height)
}

fn detail_height(item: &MenuItem) -> f32 {
    let lines = match item.action {
        Action::Open { .. } => 4.0,
        Action::Start | Action::RecycleBin => 1.0,
        Action::Downloads | Action::Submenu { .. } => 2.0,
    };
    24.0 + lines * 44.0
}

/// The selected item's name, target, arguments and icon.
fn details(ui: &mut Ui, d: &mut Data, i: usize, item: &MenuItem, r: R) {
    let k = ui.k();
    ui.fill(r, t::RADIUS * k, (255, 255, 255, 0.03));
    ui.stroke(r, t::RADIUS * k, 1.0, t::LINE);
    let label_w = 120.0 * k;
    let fx = r.x + 16.0 * k + label_w;
    let fw = r.w - label_w - 32.0 * k;
    let mut y = r.y + 12.0 * k;
    let line = 44.0 * k;
    let bind = id2("item", i) ^ id(&format!("{:?}", d.menu.path));
    let path = d.menu.path.clone();
    let label = |ui: &mut Ui, y: f32, s: &str| {
        ui.text(R::new(r.x + 16.0 * k, y, label_w, 32.0 * k), s, F::Body, t::MUTED, 0);
    };

    // Name (empty = the default name).
    label(ui, y, "Name");
    let mut name = item.name.clone().unwrap_or_default();
    let default_name = art::item_look(&MenuItem { name: None, ..item.clone() }, &d.cfg, &d.downloads_dir.clone(), false, 1, &mut Default::default()).0;
    if ui.edit(id("ed-name"), R::new(fx, y, fw, 32.0 * k), bind, &mut name, &default_name) {
        let n = name.trim().to_string();
        level(&mut d.cfg, &path)[i].name = (!n.is_empty()).then_some(n);
    }
    y += line;

    if let Action::Open { path: target, args } = &item.action {
        label(ui, y, "Opens");
        let bw = ui.button_w("Change…");
        ui.text(R::new(fx, y, fw - bw - 8.0 * k, 32.0 * k), target, F::Small, t::TEXT, 0);
        if ui.button(id("ed-path"), R::new(fx + fw - bw, y, bw, 32.0 * k), "Change…", Style::Secondary) {
            d.ask = Some(Ask::ItemPath(i));
        }
        y += line;
        label(ui, y, "Arguments");
        let mut a = args.clone().unwrap_or_default();
        if ui.edit(id("ed-args"), R::new(fx, y, fw, 32.0 * k), bind, &mut a, "None") {
            if let Action::Open { args, .. } = &mut level(&mut d.cfg, &path)[i].action {
                let a = a.trim().to_string();
                *args = (!a.is_empty()).then_some(a);
            }
        }
        y += line;
    }

    if matches!(item.action, Action::Open { .. } | Action::Submenu { .. } | Action::Downloads) {
        label(ui, y, "Icon");
        let custom = item.icon.is_some();
        let w1 = ui.button_w("Change…");
        if ui.button(id("ed-icon"), R::new(fx, y, w1, 32.0 * k), "Change…", Style::Secondary) {
            d.ask = Some(Ask::ItemIcon(i));
        }
        if custom {
            let w2 = ui.button_w("Use default");
            if ui.button(id("ed-icon-reset"), R::new(fx + w1 + 8.0 * k, y, w2, 32.0 * k), "Use default", Style::Ghost) {
                level(&mut d.cfg, &path)[i].icon = None;
            }
        }
    }
}

// ----- the Add dialog -------------------------------------------------------------------------

pub fn picker(ui: &mut Ui, d: &mut Data) {
    let started = std::time::Instant::now();
    let k = ui.k();
    let (w, h) = (ui.view.w, ui.view.h);
    ui.fill(R::new(0.0, 0.0, w, h), 0.0, (0, 0, 0, 0.5));
    let bw = (560.0 * k).min(w - 40.0 * k);
    let bh = (580.0 * k).min(h - 40.0 * k);
    let b = R::new((w - bw) / 2.0, (h - bh) / 2.0, bw, bh);
    ui.fill(b, 10.0 * k, (38, 38, 44, 1.0));
    ui.stroke(b, 10.0 * k, 1.0, (255, 255, 255, 0.12));
    let pad = 20.0 * k;
    let inner = R::new(b.x + pad, b.y + pad, b.w - 2.0 * pad, b.h - 2.0 * pad);
    ui.text(R::new(inner.x, inner.y, inner.w, 28.0 * k), "Add to the menu", F::Strong, t::TEXT, 0);
    if icon_button(ui, id("pk-close"), R::new(inner.right() - 30.0 * k, inner.y, 30.0 * k, 30.0 * k), "\u{E711}") {
        d.menu.picker = None;
        return;
    }
    let mut y = inner.y + 40.0 * k;

    // Built-in actions not in this list yet, and a group.
    let path = d.menu.path.clone();
    let here = level(&mut d.cfg, &path).clone();
    let has = |a: &Action| here.iter().any(|m| std::mem::discriminant(&m.action) == std::mem::discriminant(a));
    let builtins = [(Action::Start, "Start"), (Action::Downloads, "Downloads"), (Action::RecycleBin, "Recycle Bin")];
    let mut x = inner.x;
    let mut any = false;
    for (i, (a, label)) in builtins.iter().enumerate() {
        if has(a) {
            continue;
        }
        any = true;
        let bw = ui.button_w(label);
        if ui.button(id2("pk-builtin", i), R::new(x, y, bw, 30.0 * k), label, Style::Secondary) {
            add_item(d, MenuItem::new(a.clone()));
            d.toast(format!("Added {label}"), true);
            d.menu.picker = None;
            return;
        }
        x += bw + 8.0 * k;
    }
    if any {
        y += 42.0 * k;
    }

    ui.text(R::new(inner.x, y, inner.w, 20.0 * k), "Apps", F::Small, t::MUTED, 0);
    y += 22.0 * k;
    let Some(p) = d.menu.picker.as_mut() else { return };
    ui.edit(id("pk-search"), R::new(inner.x, y, inner.w, 34.0 * k), id("pk-search-bind"), &mut p.search, "");
    y += 42.0 * k;

    // The app list scrolls inside its own area.
    let foot = 34.0 * k + 12.0 * k;
    let area = R::new(inner.x, y, inner.w, (inner.bottom() - foot - y).max(40.0 * k));
    let found: Vec<App> = apps::filter(&p.apps, &p.search).into_iter().cloned().collect();
    let row = 40.0 * k;
    let total = found.len() as f32 * row;
    if area.contains(ui.inp.mx, ui.inp.my) {
        p.scroll -= ui.inp.wheel * 3.0 * row;
    }
    p.scroll = p.scroll.clamp(0.0, (total - area.h).max(0.0));
    let scroll = p.scroll;
    let mut chosen: Option<String> = None;
    if let Some(mut layer) = Pixmap::new(area.w.max(1.0) as u32, area.h.max(1.0) as u32) {
        {
            let inp: Input = ui.inp;
            let mut l = Ui { pm: &mut layer, mem: &mut *ui.mem, inp, ox: area.x, oy: area.y, scroll, view: area, x: 0.0, y: 0.0, w: area.w };
            let first = (scroll / row).floor() as usize;
            let last = (((scroll + area.h) / row).ceil() as usize).min(found.len());
            for (j, a) in found.iter().enumerate().take(last).skip(first) {
                let r = R::new(0.0, j as f32 * row, area.w, row - 2.0 * k);
                let resp = l.interact(id2("pk-app", j) ^ id(&a.path), r);
                if resp.hovered {
                    l.fill(r, 6.0 * k, (255, 255, 255, 0.08));
                }
                // Asking Windows for an icon can take 10-70 ms: load a few per frame, the rest next frame.
                let px = (24.0 * k) as i32;
                if art::has_icon(&d.icons, &a.path, false, px) || started.elapsed().as_millis() < 6 {
                    if let Some(ic) = art::cached_icon(&mut d.icons, &a.path, false, px) {
                        l.image(&ic, R::new(r.x + 8.0 * k, r.cy() - 12.0 * k, 24.0 * k, 24.0 * k));
                    }
                } else {
                    l.mem.animating = true;
                }
                l.text(R::new(r.x + 44.0 * k, r.y, r.w - 52.0 * k, r.h), &a.name, F::Body, t::TEXT, 0);
                if resp.clicked {
                    chosen = Some(a.path.clone());
                }
            }
            if found.is_empty() {
                l.text(R::new(0.0, 0.0, area.w, 60.0 * k), "No apps match. Try Browse.", F::Body, t::MUTED, 1);
            }
        }
        ui.pm.draw_pixmap(area.x as i32, area.y as i32, layer.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
    }
    if let Some(path) = chosen {
        d.menu.picker = None;
        add_paths(d, vec![path]);
        return;
    }

    let fy = inner.bottom() - 34.0 * k;
    let w1 = ui.button_w("Browse for an app or file…");
    if ui.button(id("pk-file"), R::new(inner.x, fy, w1, 34.0 * k), "Browse for an app or file…", Style::Secondary) {
        d.menu.picker = None;
        d.ask = Some(Ask::AddFile);
    }
    let w2 = ui.button_w("Add a folder…");
    if ui.button(id("pk-folder"), R::new(inner.x + w1 + 8.0 * k, fy, w2, 34.0 * k), "Add a folder…", Style::Secondary) {
        d.menu.picker = None;
        d.ask = Some(Ask::AddFolder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(n: usize) -> Vec<MenuItem> {
        (0..n).map(|i| MenuItem::new(Action::Open { path: format!("{i}"), args: None })).collect()
    }

    fn names(v: &[MenuItem]) -> Vec<String> {
        v.iter()
            .map(|m| match &m.action {
                Action::Open { path, .. } => path.clone(),
                Action::Submenu { items } => format!("g{}", items.len()),
                _ => "?".into(),
            })
            .collect()
    }

    #[test]
    fn selection_past_the_end_has_no_details() {
        // New group selects an item the frame's copy of the list doesn't have yet.
        let v = items(3);
        assert_eq!(selected_detail_h(&v, Some(3)), 0.0);
        assert_eq!(selected_detail_h(&v, None), 0.0);
        assert!(selected_detail_h(&v, Some(2)) > 0.0);
    }

    #[test]
    fn moves_down_and_up() {
        let mut v = items(4);
        assert_eq!(apply_drop(&mut v, 0, Drop::Before(3)), Some(2));
        assert_eq!(names(&v), ["1", "2", "0", "3"]);
        assert_eq!(apply_drop(&mut v, 3, Drop::Before(0)), Some(0));
        assert_eq!(names(&v), ["3", "1", "2", "0"]);
        // Dropping in place changes nothing.
        assert_eq!(apply_drop(&mut v, 1, Drop::Before(2)), Some(1));
        assert_eq!(names(&v), ["3", "1", "2", "0"]);
    }

    #[test]
    fn drops_into_a_group() {
        let mut v = items(3);
        v.insert(1, MenuItem::new(Action::Submenu { items: Vec::new() }));
        // [0, g0, 1, 2]: put "2" into the group.
        assert_eq!(apply_drop(&mut v, 3, Drop::Into(1)), Some(1));
        assert_eq!(names(&v), ["0", "g1", "1"]);
        // Not into something that isn't a group.
        assert_eq!(apply_drop(&mut v, 0, Drop::Into(2)), Some(0));
        assert_eq!(names(&v), ["0", "g1", "1"]);
        // A drag that started on a row since deleted changes nothing.
        assert_eq!(apply_drop(&mut v, 5, Drop::Into(1)), Some(5));
        assert_eq!(names(&v), ["0", "g1", "1"]);
    }

    #[test]
    fn path_stops_at_missing_groups() {
        let mut c = Config::default();
        c.menu = Some(vec![MenuItem::new(Action::Submenu { items: items(2) })]);
        assert_eq!(valid_path(&c, &[0]), vec![0]);
        assert_eq!(valid_path(&c, &[0, 1]), vec![0]);
        assert_eq!(valid_path(&c, &[3]), Vec::<usize>::new());
        assert_eq!(names(level(&mut c, &[0])), ["0", "1"]);
    }
}
