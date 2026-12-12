//! Pie menu geometry (where slices go, which one the pointer points at) and drawing.
//! All sizes are physical pixels; positions are relative to the hub (the button's centre).

use crate::config::Edge;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use tiny_skia::{Color, FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

/// Most slices in one fan before the rest go into "More…".
pub const FAN_MAX: usize = 6;

pub struct Slot {
    pub x: f32,
    pub y: f32,
    pub angle: f32,
}

pub struct Geometry {
    pub k: f32,
    pub hub_r: f32,
    #[allow(dead_code)]
    pub ring: f32,
    pub item_r: f32,
    pub icon: i32,
    /// Inside this radius nothing is chosen.
    pub dead: f32,
    /// Radius of the dark plate behind the slices.
    pub plate: f32,
    pub step: f32,
    pub slots: Vec<Slot>,
}

impl Geometry {
    /// Side of the square window that holds the whole pie, centred on the hub.
    pub fn side(&self) -> i32 {
        (self.plate * 2.0 + 4.0).ceil() as i32
    }
}

fn wrap(a: f32) -> f32 {
    let mut a = a % TAU;
    if a > PI {
        a -= TAU;
    }
    if a < -PI {
        a += TAU;
    }
    a
}

/// Lays out `n` slices in a fan that opens away from `edge`.
/// `room_up` / `room_down`: space between the hub and the top / bottom of the screen,
/// used to turn the fan so no slice falls off screen near a corner.
pub fn layout(n: usize, edge: Edge, k: f32, hub_r: f32, room_up: f32, room_down: f32) -> Geometry {
    let item_r = (26.0 * k).round();
    let gap = 10.0 * k;
    let step = if n > 1 { (36f32.to_radians()).min(170f32.to_radians() / (n - 1) as f32) } else { 50f32.to_radians() };
    let needed = if n > 1 { (2.0 * item_r + gap) / (2.0 * (step / 2.0).sin()) } else { 0.0 };
    let ring = (hub_r + item_r + 40.0 * k).max(needed).round();
    let (centre, dir) = match edge {
        Edge::Right => (PI, 1.0),
        Edge::Left => (0.0, -1.0),
    };
    let angles = |tilt: f32| -> Vec<f32> {
        (0..n).map(|i| centre + dir * (((n as f32 - 1.0) / 2.0 - i as f32) * step) + tilt).collect()
    };
    // Turn the fan (up to 80°) until every slice fits between the top and bottom of the screen.
    let overflow = |a: &[f32]| -> f32 {
        a.iter()
            .map(|t| {
                let y = ring * t.sin();
                ((y - item_r) + room_up).min(0.0).abs() + ((y + item_r) - room_down).max(0.0)
            })
            .sum()
    };
    let mut best = (f32::MAX, 0.0f32);
    'search: for deg in (0..=80).step_by(5) {
        for sign in [1.0f32, -1.0] {
            let tilt = (deg as f32).to_radians() * sign;
            let o = overflow(&angles(tilt));
            if o < best.0 {
                best = (o, tilt);
            }
            if o <= 0.0 {
                break 'search;
            }
        }
    }
    let slots = angles(best.1)
        .into_iter()
        .map(|a| Slot { x: ring * a.cos(), y: ring * a.sin(), angle: wrap(a) })
        .collect();
    Geometry {
        k,
        hub_r,
        ring,
        item_r,
        icon: (32.0 * k).round() as i32,
        dead: hub_r + 6.0 * k,
        plate: ring + item_r + 12.0 * k,
        step,
        slots,
    }
}

/// The slice the pointer points at, by direction once it is out of the dead zone.
pub fn pick(g: &Geometry, dx: f32, dy: f32) -> Option<usize> {
    if (dx * dx + dy * dy).sqrt() < g.dead {
        return None;
    }
    let a = dy.atan2(dx);
    let (i, diff) = g
        .slots
        .iter()
        .enumerate()
        .map(|(i, s)| (i, wrap(a - s.angle).abs()))
        .min_by(|x, y| x.1.total_cmp(&y.1))?;
    (diff <= g.step / 2.0 + 25f32.to_radians()).then_some(i)
}

// ----- drawing -------------------------------------------------------------------------

fn circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Color) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(c);
        pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn ring_stroke(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, w: f32, c: Color) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(c);
        let st = Stroke { width: w, ..Default::default() };
        pm.stroke_path(&p, &paint, &st, Transform::identity(), None);
    }
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::from_rgba8(r, g, b, (a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// The floating button: a dark disc with soft white rings, like iPhone's AssistiveTouch.
pub fn draw_button(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, pressed: bool) {
    circle(pm, cx, cy, r, rgba(26, 26, 30, if pressed { 0.9 } else { 0.78 }));
    ring_stroke(pm, cx, cy, r - 0.5, 1.0, rgba(255, 255, 255, 0.18));
    circle(pm, cx, cy, r * 0.70, rgba(255, 255, 255, 0.20));
    circle(pm, cx, cy, r * 0.52, rgba(255, 255, 255, 0.32));
    circle(pm, cx, cy, r * 0.35, rgba(255, 255, 255, if pressed { 0.75 } else { 0.92 }));
}

/// A small accent dot at the top of the button: an update is ready.
pub fn draw_badge(pm: &mut Pixmap, cx: f32, cy: f32, r: f32) {
    let d = r * 0.7071;
    let (x, y, br) = (cx + d * 0.92, cy - d * 0.92, (r * 0.22).max(3.5));
    circle(pm, x, y, br + 1.2, rgba(18, 18, 22, 0.9));
    circle(pm, x, y, br, rgba(255, 150, 60, 1.0));
}

/// The hub in a submenu: a back arrow.
fn draw_back(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, edge: Edge) {
    circle(pm, cx, cy, r, rgba(26, 26, 30, 0.9));
    ring_stroke(pm, cx, cy, r - 0.5, 1.0, rgba(255, 255, 255, 0.25));
    let s = r * 0.32;
    // Points toward the screen edge, back where the pie came from.
    let d = if edge == Edge::Right { 1.0 } else { -1.0 };
    let mut pb = PathBuilder::new();
    pb.move_to(cx - d * s * 0.5, cy - s);
    pb.line_to(cx + d * s * 0.5, cy);
    pb.line_to(cx - d * s * 0.5, cy + s);
    if let Some(p) = pb.finish() {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(rgba(255, 255, 255, 0.95));
        let st = Stroke { width: r * 0.12, line_cap: tiny_skia::LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
        pm.stroke_path(&p, &paint, &st, Transform::identity(), None);
    }
}

/// Three dots, for "More…" slices without their own icon.
pub fn more_icon(px: i32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(px as u32, px as u32)?;
    let s = px as f32;
    for i in 0..3 {
        circle(&mut pm, s * (0.25 + 0.25 * i as f32), s / 2.0, s * 0.09, rgba(255, 255, 255, 0.95));
    }
    Some(pm)
}

pub struct SliceView<'a> {
    pub icon: Option<&'a Pixmap>,
    pub running: bool,
}

/// Draws the open pie into `pm`, whose centre is the hub.
pub fn draw_pie(pm: &mut Pixmap, g: &Geometry, slices: &[SliceView], selected: Option<usize>, edge: Edge, depth: usize) {
    pm.fill(Color::TRANSPARENT);
    let (cx, cy) = (pm.width() as f32 / 2.0, pm.height() as f32 / 2.0);
    circle(pm, cx, cy, g.plate, rgba(18, 18, 22, 0.66));
    ring_stroke(pm, cx, cy, g.plate - 0.5, 1.0, rgba(255, 255, 255, 0.10));
    for (i, (slot, v)) in g.slots.iter().zip(slices).enumerate() {
        let on = selected == Some(i);
        let (x, y) = (cx + slot.x, cy + slot.y);
        let scale = if on { 1.12 } else { 1.0 };
        circle(pm, x, y, g.item_r * scale, rgba(255, 255, 255, if on { 0.30 } else { 0.10 }));
        if let Some(icon) = v.icon {
            let s = scale * g.icon as f32 / icon.width().max(1) as f32;
            let t = Transform::from_row(s, 0.0, 0.0, s, x - icon.width() as f32 * s / 2.0, y - icon.height() as f32 * s / 2.0);
            let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
            pm.draw_pixmap(0, 0, icon.as_ref(), &paint, t, None);
        }
        if v.running {
            // A dot just outside the slice, on the side away from the hub.
            let (ux, uy) = (slot.angle.cos(), slot.angle.sin());
            let d = g.item_r * scale + 5.0 * g.k;
            circle(pm, x + ux * d, y + uy * d, 2.5 * g.k, rgba(255, 255, 255, 0.9));
        }
    }
    if depth > 0 {
        draw_back(pm, cx, cy, g.hub_r, edge);
    } else {
        draw_button(pm, cx, cy, g.hub_r, true);
    }
    let _ = FRAC_PI_2;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geo(n: usize, edge: Edge) -> Geometry {
        layout(n, edge, 1.0, 24.0, 1000.0, 1000.0)
    }

    #[test]
    fn fan_opens_away_from_the_edge() {
        for n in 1..=FAN_MAX {
            for s in &geo(n, Edge::Right).slots {
                assert!(s.x < 0.0, "right-edge fan must open to the left");
            }
            for s in &geo(n, Edge::Left).slots {
                assert!(s.x > 0.0, "left-edge fan must open to the right");
            }
        }
    }

    #[test]
    fn first_slice_is_on_top() {
        let g = geo(5, Edge::Right);
        assert!(g.slots[0].y < g.slots[4].y);
        let g = geo(5, Edge::Left);
        assert!(g.slots[0].y < g.slots[4].y);
    }

    #[test]
    fn slices_do_not_overlap() {
        let g = geo(FAN_MAX, Edge::Right);
        for w in g.slots.windows(2) {
            let d = ((w[0].x - w[1].x).powi(2) + (w[0].y - w[1].y).powi(2)).sqrt();
            assert!(d >= 2.0 * g.item_r, "{d}");
        }
    }

    #[test]
    fn picks_by_direction_not_distance() {
        let g = geo(5, Edge::Right);
        let s = &g.slots[1];
        // A short flick toward slice 1, well inside the ring, still picks it.
        let f = (g.dead + 4.0) / g.ring;
        assert_eq!(pick(&g, s.x * f, s.y * f), Some(1));
        // Far beyond the ring too.
        assert_eq!(pick(&g, s.x * 3.0, s.y * 3.0), Some(1));
        // Inside the dead zone nothing is picked.
        assert_eq!(pick(&g, s.x * 0.1, s.y * 0.1), None);
        // Toward the screen edge (behind the button) nothing is picked.
        assert_eq!(pick(&g, 100.0, 0.0), None);
    }

    #[test]
    fn turns_near_the_top_of_the_screen() {
        let g = layout(5, Edge::Right, 1.0, 24.0, 30.0, 1000.0);
        for s in &g.slots {
            assert!(s.y - g.item_r >= -30.0 - 0.5, "slice off the top: {}", s.y);
        }
    }
}

#[cfg(test)]
mod icon_file {
    /// Writes `assets/pier.ico` from the real button art. Run after changing how the button looks:
    /// `cargo test -p pier write_app_icon -- --ignored`
    #[test]
    #[ignore]
    fn write_app_icon() {
        let sizes = [16u32, 20, 24, 32, 40, 48, 64, 256];
        let pngs: Vec<Vec<u8>> = sizes
            .iter()
            .map(|&px| {
                let mut pm = tiny_skia::Pixmap::new(px, px).unwrap();
                let s = px as f32;
                super::draw_button(&mut pm, s / 2.0, s / 2.0, s / 2.0 - 0.5, false);
                pm.encode_png().unwrap()
            })
            .collect();
        // ICO: a 6-byte header, a 16-byte entry per image, then the PNGs.
        let mut out = vec![0, 0, 1, 0, sizes.len() as u8, 0];
        let mut offset = 6 + 16 * sizes.len();
        for (&px, png) in sizes.iter().zip(&pngs) {
            let b = if px >= 256 { 0 } else { px as u8 };
            out.extend([b, b, 0, 0, 1, 0, 32, 0]);
            out.extend((png.len() as u32).to_le_bytes());
            out.extend((offset as u32).to_le_bytes());
            offset += png.len();
        }
        for png in &pngs {
            out.extend(png);
        }
        std::fs::create_dir_all("assets").unwrap();
        std::fs::write("assets/pier.ico", out).unwrap();
    }
}
