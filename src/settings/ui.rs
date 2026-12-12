//! A tiny immediate-mode toolkit: each frame lays out and draws the page with tiny-skia and
//! Windows text, and reports clicks. Text boxes are real Windows EDIT controls placed on top.

use super::theme::{self as t, Rgba};
use crate::layered::{self, Align};
use crate::util::{from_wide, wide};
use std::collections::HashMap;
use tiny_skia::{Color, FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::HFONT;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn inset(&self, dx: f32, dy: f32) -> Self {
        Self::new(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0))
    }
}

/// Mouse state for one frame, in window pixels.
#[derive(Clone, Copy, Default)]
pub struct Input {
    pub mx: f32,
    pub my: f32,
    pub down: bool,
    /// The button went down / up since the last frame.
    pub pressed: bool,
    pub released: bool,
    pub wheel: f32,
}

impl Input {
    /// Input that touches nothing (for the layer under a dialog).
    pub fn none() -> Self {
        Self { mx: -1e6, my: -1e6, ..Default::default() }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum F {
    Body,
    Small,
    Strong,
    Section,
    Title,
    Badge,
    /// Segoe Fluent Icons glyphs.
    Icon,
    IconSmall,
}

pub struct Edit {
    pub hwnd: HWND,
    pub text: String,
    pub changed: bool,
    bind: u64,
    used: bool,
}

/// What lives between frames.
pub struct Mem {
    pub parent: HWND,
    pub dpi: u32,
    fonts: HashMap<F, HFONT>,
    pub edit_font: HFONT,
    texts: HashMap<(String, F, i32, i32, u32, u8), Option<Pixmap>>,
    /// Pixel bytes held by `texts`; the cache starts over past a budget.
    text_bytes: usize,
    wraps: HashMap<(String, F, i32), Vec<String>>,
    widths: HashMap<(String, F), f32>,
    /// The control the mouse is holding down.
    pub active: Option<u64>,
    anims: HashMap<u64, f32>,
    pub animating: bool,
    pub dt: f32,
    pub hand: bool,
    pub edits: HashMap<u64, Edit>,
    /// Control id (in WM_COMMAND) to edit id.
    pub edit_ids: HashMap<u16, u64>,
    next_ctrl: u16,
    /// Set while Pier itself changes an edit's text, so EN_CHANGE isn't taken as typing.
    pub setting_text: bool,
    /// While a dialog covers the page, its text boxes stay hidden.
    pub no_edits: bool,
}

impl Mem {
    pub fn new(parent: HWND, dpi: u32) -> Self {
        let mut m = Self {
            parent,
            dpi,
            fonts: HashMap::new(),
            edit_font: HFONT::default(),
            texts: HashMap::new(),
            text_bytes: 0,
            wraps: HashMap::new(),
            widths: HashMap::new(),
            active: None,
            anims: HashMap::new(),
            animating: false,
            dt: 0.016,
            hand: false,
            edits: HashMap::new(),
            edit_ids: HashMap::new(),
            next_ctrl: 100,
            setting_text: false,
            no_edits: false,
        };
        m.set_dpi(dpi);
        m
    }

    pub fn k(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi.max(96);
        let d = self.dpi;
        self.fonts = [
            (F::Body, layered::font(d, 10.5, false)),
            (F::Small, layered::font(d, 9.0, false)),
            (F::Strong, layered::font(d, 10.5, true)),
            (F::Section, layered::font(d, 10.5, true)),
            (F::Title, layered::font(d, 20.0, true)),
            (F::Badge, layered::font(d, 7.5, true)),
            // shortcut: Windows 11's icon font; Windows 10 has "Segoe MDL2 Assets" with the same codes, add a fallback if Pier targets it.
            (F::Icon, layered::font_face(d, 12.0, false, "Segoe Fluent Icons")),
            (F::IconSmall, layered::font_face(d, 9.0, false, "Segoe Fluent Icons")),
        ]
        .into_iter()
        .collect();
        self.edit_font = layered::font(d, 10.5, false);
        self.texts.clear();
        self.text_bytes = 0;
        self.wraps.clear();
        self.widths.clear();
        for e in self.edits.values() {
            unsafe {
                SendMessageW(e.hwnd, WM_SETFONT, WPARAM(self.edit_font.0 as usize), LPARAM(1));
            }
        }
    }

    pub fn font(&self, f: F) -> HFONT {
        self.fonts[&f]
    }

    pub fn text_w(&mut self, s: &str, f: F) -> f32 {
        let key = (s.to_string(), f);
        if let Some(w) = self.widths.get(&key) {
            return *w;
        }
        let w = layered::measure(s, self.font(f)).0 as f32;
        self.widths.insert(key, w);
        w
    }

    /// `s` as pixels, only as wide as the text (or `w`, cut off with "...", when it doesn't fit).
    fn text_pm(&mut self, s: &str, f: F, w: i32, h: i32, c: Rgba, align: u8) -> Option<&Pixmap> {
        let tw = (self.text_w(s, f).ceil() as i32 + 2).min(w);
        let fits = tw < w;
        // Text that fits is cached once whatever box it sits in; `Ui::text` places it.
        let key = (s.to_string(), f, if fits { -1 } else { w }, h, u32::from_le_bytes([c.0, c.1, c.2, (c.3 * 255.0) as u8]), if fits { 0 } else { align });
        if !self.texts.contains_key(&key) {
            if self.text_bytes > 6 << 20 {
                self.texts.clear();
                self.text_bytes = 0;
            }
            let a = match align {
                _ if fits => Align::Left,
                1 => Align::Center,
                2 => Align::Right,
                _ => Align::Left,
            };
            let p = layered::text(s, self.font(f), if fits { tw } else { w }.max(1), h.max(1), c, a);
            self.text_bytes += p.as_ref().map_or(0, |p| p.data().len());
            self.texts.insert(key.clone(), p);
        }
        self.texts.get(&key).and_then(Option::as_ref)
    }

    /// Splits `s` into lines no wider than `width`.
    pub fn wrap(&mut self, s: &str, f: F, width: f32) -> Vec<String> {
        let key = (s.to_string(), f, width as i32);
        if let Some(v) = self.wraps.get(&key) {
            return v.clone();
        }
        let mut lines = Vec::new();
        for para in s.split('\n') {
            let mut line = String::new();
            for word in para.split(' ') {
                let cand = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if !line.is_empty() && self.text_w(&cand, f) > width {
                    lines.push(std::mem::take(&mut line));
                    line = word.to_string();
                } else {
                    line = cand;
                }
            }
            lines.push(line);
        }
        self.wraps.insert(key, lines.clone());
        lines
    }

    /// Moves `id`'s value toward `target` over about `secs`; keeps frames coming until it settles.
    pub fn anim(&mut self, id: u64, target: f32, secs: f32) -> f32 {
        let dt = self.dt;
        let v = self.anims.entry(id).or_insert(target);
        let a = 1.0 - (-dt / (secs / 3.0).max(0.001)).exp();
        *v += (target - *v) * a;
        if (target - *v).abs() < 0.003 {
            *v = target;
        } else {
            self.animating = true;
        }
        *v
    }

    pub fn begin_frame(&mut self) {
        self.animating = false;
        self.hand = false;
        for e in self.edits.values_mut() {
            e.used = false;
        }
    }

    /// Hides text boxes the frame didn't place.
    pub fn end_frame(&mut self, input: &Input) {
        if input.released {
            self.active = None;
        }
        for e in self.edits.values() {
            if !e.used {
                unsafe {
                    let _ = ShowWindow(e.hwnd, SW_HIDE);
                }
            }
        }
    }

    /// Called on EN_CHANGE.
    pub fn edit_changed(&mut self, ctrl: u16) -> bool {
        if self.setting_text {
            return false;
        }
        let Some(id) = self.edit_ids.get(&ctrl) else { return false };
        let Some(e) = self.edits.get_mut(id) else { return false };
        let mut buf = vec![0u16; 1024];
        let n = unsafe { GetWindowTextW(e.hwnd, &mut buf) } as usize;
        e.text = from_wide(&buf[..n]);
        e.changed = true;
        true
    }
}

pub fn id(s: &str) -> u64 {
    // FNV-1a: stable and tiny.
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

pub fn id2(s: &str, i: usize) -> u64 {
    id(s) ^ ((i as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

pub fn color(c: Rgba) -> Color {
    Color::from_rgba8(c.0, c.1, c.2, (c.3.clamp(0.0, 1.0) * 255.0) as u8)
}

#[derive(Default, Clone, Copy)]
pub struct Resp {
    pub hovered: bool,
    pub pressed: bool,
    pub held: bool,
    pub clicked: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Style {
    Primary,
    Secondary,
    Danger,
    Ghost,
}

/// One drawing layer: a pixmap shown at (`ox`, `oy`) in the window, scrolled by `scroll`.
pub struct Ui<'a> {
    pub pm: &'a mut Pixmap,
    pub mem: &'a mut Mem,
    pub inp: Input,
    pub ox: f32,
    pub oy: f32,
    pub scroll: f32,
    /// Where this layer can be seen and clicked, in window pixels.
    pub view: R,
    /// Layout cursor (layer coordinates, before scrolling) and column width.
    pub x: f32,
    pub y: f32,
    pub w: f32,
}

impl<'a> Ui<'a> {
    pub fn k(&self) -> f32 {
        self.mem.k()
    }

    /// Mouse position in layer coordinates, if over this layer.
    pub fn mouse(&self) -> Option<(f32, f32)> {
        self.view.contains(self.inp.mx, self.inp.my).then(|| (self.inp.mx - self.ox, self.inp.my - self.oy + self.scroll))
    }

    pub fn hover(&self, r: R) -> bool {
        self.mouse().is_some_and(|(x, y)| r.contains(x, y))
    }

    pub fn interact(&mut self, id: u64, r: R) -> Resp {
        let over = self.hover(r);
        let free = self.mem.active.is_none() || self.mem.active == Some(id);
        let hovered = over && free;
        let mut resp = Resp { hovered, ..Default::default() };
        if hovered && self.inp.pressed {
            self.mem.active = Some(id);
            resp.pressed = true;
        }
        resp.held = self.mem.active == Some(id) && self.inp.down;
        if self.mem.active == Some(id) && self.inp.released && over {
            resp.clicked = true;
        }
        if hovered {
            self.mem.hand = true;
        }
        resp
    }

    // ----- drawing (layer coordinates) -------------------------------------------------------

    fn sy(&self, y: f32) -> f32 {
        y - self.scroll
    }

    pub fn fill(&mut self, r: R, radius: f32, c: Rgba) {
        if c.3 <= 0.0 {
            return;
        }
        let y = self.sy(r.y);
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(color(c));
        if radius <= 0.0 {
            if let Some(rect) = Rect::from_xywh(r.x, y, r.w, r.h) {
                self.pm.fill_rect(rect, &paint, Transform::identity(), None);
            }
        } else if let Some(p) = crate::art::rounded_rect(r.x, y, r.w, r.h, radius) {
            self.pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    pub fn stroke(&mut self, r: R, radius: f32, width: f32, c: Rgba) {
        let y = self.sy(r.y);
        let h = width / 2.0;
        let Some(p) = crate::art::rounded_rect(r.x + h, y + h, r.w - width, r.h - width, radius) else { return };
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(color(c));
        self.pm.stroke_path(&p, &paint, &Stroke { width, ..Default::default() }, Transform::identity(), None);
    }

    pub fn circle(&mut self, cx: f32, cy: f32, rad: f32, c: Rgba) {
        let Some(p) = PathBuilder::from_circle(cx, self.sy(cy), rad) else { return };
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(color(c));
        self.pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
    }

    /// Text in `r`, vertically centred, cut with "..." if too long. `align`: 0 left, 1 centre, 2 right.
    pub fn text(&mut self, r: R, s: &str, f: F, c: Rgba, align: u8) {
        if s.is_empty() || r.w < 1.0 {
            return;
        }
        let y = self.sy(r.y);
        if y > self.pm.height() as f32 || y + r.h < 0.0 {
            return;
        }
        if let Some(p) = self.mem.text_pm(s, f, r.w.ceil() as i32, r.h.ceil() as i32, c, align) {
            let pw = p.width() as f32;
            let x = match align {
                1 => r.x + (r.w - pw) / 2.0,
                2 => r.x + r.w - pw,
                _ => r.x,
            };
            self.pm.draw_pixmap(x.round() as i32, y.round() as i32, p.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }

    /// Wrapped text starting at (x, y), `width` wide. Returns the height used.
    pub fn para(&mut self, x: f32, y: f32, width: f32, s: &str, f: F, c: Rgba) -> f32 {
        let lh = self.line_h(f);
        let lines = self.mem.wrap(s, f, width);
        for (i, l) in lines.iter().enumerate() {
            self.text(R::new(x, y + i as f32 * lh, width, lh), l, f, c, 0);
        }
        lines.len() as f32 * lh
    }

    pub fn line_h(&self, f: F) -> f32 {
        let k = self.k();
        match f {
            F::Title => 34.0 * k,
            F::Small | F::Badge => 17.0 * k,
            _ => 20.0 * k,
        }
    }

    pub fn image(&mut self, img: &Pixmap, r: R) {
        let y = self.sy(r.y);
        let s = (r.w / img.width().max(1) as f32).min(r.h / img.height().max(1) as f32);
        let (w, h) = (img.width() as f32 * s, img.height() as f32 * s);
        if (s - 1.0).abs() < 0.001 {
            // Same size: a plain copy, much faster than filtering.
            let (x, y) = ((r.x + (r.w - w) / 2.0).round() as i32, (y + (r.h - h) / 2.0).round() as i32);
            self.pm.draw_pixmap(x, y, img.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            return;
        }
        let t = Transform::from_row(s, 0.0, 0.0, s, r.x + (r.w - w) / 2.0, y + (r.h - h) / 2.0);
        let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
        self.pm.draw_pixmap(0, 0, img.as_ref(), &paint, t, None);
    }

    // ----- layout ----------------------------------------------------------------------------

    pub fn title(&mut self, s: &str) {
        let h = self.line_h(F::Title);
        self.text(R::new(self.x, self.y, self.w, h), s, F::Title, t::TEXT, 0);
        self.y += h + 18.0 * self.k();
    }

    pub fn section(&mut self, s: &str) {
        let k = self.k();
        self.y += 14.0 * k;
        self.text(R::new(self.x + 2.0 * k, self.y, self.w, 20.0 * k), s, F::Section, t::TEXT, 0);
        self.y += 28.0 * k;
    }

    pub fn note(&mut self, s: &str) {
        let k = self.k();
        let h = self.para(self.x + 2.0 * k, self.y, self.w - 4.0 * k, s, F::Small, t::MUTED);
        self.y += h + 8.0 * k;
    }

    /// Takes the next row's rectangle.
    pub fn row(&mut self, h: f32) -> R {
        let r = R::new(self.x, self.y, self.w, h * self.k());
        self.y += r.h + t::GAP * self.k();
        r
    }

    /// A row's card background, lighter while hovered.
    pub fn card(&mut self, id: u64, r: R, hovered: bool) {
        let a = self.mem.anim(id ^ 0xC0FFEE, if hovered { 1.0 } else { 0.0 }, t::FAST);
        let k = self.k();
        self.fill(r, t::RADIUS * k, t::lerp(t::CARD, t::CARD_HOVER, a));
    }

    /// Title and description on the left of a row; `room` is the width left for them.
    pub fn row_text(&mut self, r: R, title: &str, desc: &str, room: f32) {
        let k = self.k();
        let x = r.x + 16.0 * k;
        if desc.is_empty() {
            self.text(R::new(x, r.y, room, r.h), title, F::Body, t::TEXT, 0);
        } else {
            self.text(R::new(x, r.cy() - 19.0 * k, room, 20.0 * k), title, F::Body, t::TEXT, 0);
            self.text(R::new(x, r.cy() + 1.0 * k, room, 18.0 * k), desc, F::Small, t::MUTED, 0);
        }
    }

    fn row_h(desc: &str) -> f32 {
        if desc.is_empty() { t::ROW_H } else { t::ROW_H_DESC }
    }

    // ----- controls --------------------------------------------------------------------------

    pub fn button(&mut self, id: u64, r: R, label: &str, style: Style) -> bool {
        let resp = self.interact(id, r);
        let k = self.k();
        let hov = self.mem.anim(id ^ 0xB, if resp.hovered { 1.0 } else { 0.0 }, t::FAST);
        let (bg, fg) = match style {
            Style::Primary => (t::lerp(t::ACCENT, (120, 172, 255, 1.0), hov), t::ACCENT_TEXT),
            Style::Secondary => (t::lerp((255, 255, 255, 0.08), (255, 255, 255, 0.14), hov), t::TEXT),
            Style::Danger => (t::lerp((255, 110, 110, 0.14), (255, 110, 110, 0.24), hov), t::DANGER),
            Style::Ghost => (t::lerp((255, 255, 255, 0.0), (255, 255, 255, 0.08), hov), t::LINK),
        };
        let bg = if resp.held { t::alpha(bg, 0.8) } else { bg };
        self.fill(r, 5.0 * k, bg);
        if style == Style::Secondary {
            self.stroke(r, 5.0 * k, 1.0, t::LINE);
        }
        self.text(r, label, F::Body, fg, 1);
        resp.clicked
    }

    /// Width a button needs for `label`.
    pub fn button_w(&mut self, label: &str) -> f32 {
        self.mem.text_w(label, F::Body) + 28.0 * self.k()
    }

    pub fn switch(&mut self, id: u64, r: R, on: bool) {
        let k = self.k();
        let t_on = self.mem.anim(id ^ 0x5, if on { 1.0 } else { 0.0 }, t::FAST);
        self.fill(r, r.h / 2.0, t::lerp((255, 255, 255, 0.0), t::ACCENT, t_on));
        if t_on < 0.99 {
            self.stroke(r, r.h / 2.0, 1.0, t::alpha(t::KNOB_OFF, 1.0 - t_on));
        }
        let rad = (6.0 + 1.0 * t_on) * k;
        let cx = r.x + r.h / 2.0 + t_on * (r.w - r.h);
        self.circle(cx, r.cy(), rad, t::lerp(t::KNOB_OFF, (255, 255, 255, 1.0), t_on));
    }

    pub fn toggle_row(&mut self, id: u64, title: &str, desc: &str, v: &mut bool) -> bool {
        let r = self.row(Self::row_h(desc));
        let resp = self.interact(id, r);
        self.card(id, r, resp.hovered);
        let k = self.k();
        self.row_text(r, title, desc, r.w - 140.0 * k);
        let sw = R::new(r.right() - 20.0 * k - 40.0 * k, r.cy() - 10.0 * k, 40.0 * k, 20.0 * k);
        let label = if *v { "On" } else { "Off" };
        self.text(R::new(sw.x - 44.0 * k, r.y, 34.0 * k, r.h), label, F::Body, t::MUTED, 2);
        self.switch(id, sw, *v);
        if resp.clicked {
            *v = !*v;
            return true;
        }
        false
    }

    /// A slider from `min` to `max` in steps of `step`; `fmt` writes the value beside it.
    #[allow(clippy::too_many_arguments)]
    pub fn slider_row(&mut self, id: u64, title: &str, desc: &str, v: &mut f32, min: f32, max: f32, step: f32, fmt: &dyn Fn(f32) -> String) -> bool {
        let r = self.row(Self::row_h(desc));
        let k = self.k();
        let track = R::new(r.right() - 20.0 * k - 200.0 * k, r.cy() - 10.0 * k, 200.0 * k, 20.0 * k);
        let resp = self.interact(id, track);
        let row_hover = self.hover(r);
        self.card(id, r, row_hover || resp.held);
        self.row_text(r, title, desc, r.w - 330.0 * k);
        let mut changed = false;
        if resp.held && let Some((mx, _)) = self.mouse() {
            let f = ((mx - track.x) / track.w).clamp(0.0, 1.0);
            let nv = ((min + f * (max - min)) / step).round() * step;
            let nv = nv.clamp(min, max);
            if (nv - *v).abs() > f32::EPSILON {
                *v = nv;
                changed = true;
            }
        }
        let f = ((*v - min) / (max - min)).clamp(0.0, 1.0);
        let line = R::new(track.x, track.cy() - 2.0 * k, track.w, 4.0 * k);
        self.fill(line, 2.0 * k, (255, 255, 255, 0.16));
        self.fill(R::new(line.x, line.y, line.w * f, line.h), 2.0 * k, t::ACCENT);
        let grow = self.mem.anim(id ^ 0x7, if resp.hovered || resp.held { 1.0 } else { 0.0 }, t::FAST);
        let kx = track.x + f * track.w;
        self.circle(kx, track.cy(), 10.0 * k, (52, 52, 58, 1.0));
        self.circle(kx, track.cy(), (5.0 + 1.5 * grow) * k, t::ACCENT);
        self.text(R::new(track.x - 76.0 * k, r.y, 66.0 * k, r.h), &fmt(*v), F::Body, t::MUTED, 2);
        changed
    }

    /// A segmented choice on the right of a row.
    pub fn choice_row(&mut self, id: u64, title: &str, desc: &str, options: &[&str], v: &mut usize) -> bool {
        let r = self.row(Self::row_h(desc));
        let k = self.k();
        let widths: Vec<f32> = options.iter().map(|o| self.mem.text_w(o, F::Body) + 28.0 * k).collect();
        let total: f32 = widths.iter().sum::<f32>() + 4.0 * k;
        let seg = R::new(r.right() - 20.0 * k - total, r.cy() - 16.0 * k, total, 32.0 * k);
        let row_hover = self.hover(r);
        self.card(id, r, row_hover);
        self.row_text(r, title, desc, r.w - total - 50.0 * k);
        self.fill(seg, 6.0 * k, (0, 0, 0, 0.25));
        let mut x = seg.x + 2.0 * k;
        let mut changed = false;
        for (i, (o, w)) in options.iter().zip(&widths).enumerate() {
            let b = R::new(x, seg.y + 2.0 * k, *w, seg.h - 4.0 * k);
            let resp = self.interact(id2("seg", i) ^ id, b);
            let on = *v == i;
            if on {
                self.fill(b, 5.0 * k, t::ACCENT);
            } else if resp.hovered {
                self.fill(b, 5.0 * k, (255, 255, 255, 0.08));
            }
            self.text(b, o, F::Body, if on { t::ACCENT_TEXT } else { t::TEXT }, 1);
            if resp.clicked && !on {
                *v = i;
                changed = true;
            }
            x += w;
        }
        changed
    }

    /// A row with an optional icon, a title, a value line, and buttons on the right.
    /// Returns the index of the button clicked.
    pub fn action_row(&mut self, id: u64, icon: Option<&Pixmap>, title: &str, value: &str, buttons: &[(&str, Style)]) -> Option<usize> {
        let r = self.row(t::ROW_H_DESC);
        let k = self.k();
        let row_hover = self.hover(r);
        self.card(id, r, row_hover);
        let widths: Vec<f32> = buttons.iter().map(|(b, _)| self.button_w(b)).collect();
        let total: f32 = widths.iter().sum::<f32>() + 8.0 * k * buttons.len() as f32;
        let mut tx = r.x;
        if let Some(img) = icon {
            self.image(img, R::new(r.x + 16.0 * k, r.cy() - 14.0 * k, 28.0 * k, 28.0 * k));
            tx += 40.0 * k;
        }
        self.row_text(R::new(tx, r.y, r.w, r.h), title, value, r.w - (tx - r.x) - total - 40.0 * k);
        let mut x = r.right() - 20.0 * k - total + 8.0 * k;
        let mut hit = None;
        for (i, ((label, style), w)) in buttons.iter().zip(&widths).enumerate() {
            let b = R::new(x, r.cy() - t::CONTROL_H * k / 2.0, *w, t::CONTROL_H * k);
            if self.button(id2("btn", i) ^ id, b, label, *style) {
                hit = Some(i);
            }
            x += w + 8.0 * k;
        }
        hit
    }

    /// A single-line text box (a real Windows EDIT control) at `r`.
    /// `bind` names what it edits: when it changes, the box takes `value` afresh.
    pub fn edit(&mut self, id: u64, r: R, bind: u64, value: &mut String, placeholder: &str) -> bool {
        let k = self.k();
        if self.mem.no_edits {
            self.fill(r, 4.0 * k, t::FIELD);
            let (s, c) = if value.is_empty() { (placeholder, t::FAINT) } else { (value.as_str(), t::TEXT) };
            self.text(r.inset(9.0 * k, 0.0), s, F::Body, c, 0);
            return false;
        }
        let focused = self.mem.edits.get(&id).is_some_and(|e| unsafe { GetFocus() } == e.hwnd);
        self.fill(r, 4.0 * k, t::FIELD);
        self.stroke(r, 4.0 * k, 1.0, t::LINE);
        if focused {
            self.fill(R::new(r.x + 2.0 * k, r.bottom() - 2.0 * k, r.w - 4.0 * k, 2.0 * k), 1.0 * k, t::ACCENT);
        }
        // Window position; hidden unless fully visible.
        let fh = 20.0 * k;
        let (wx, wy) = (self.ox + r.x + 9.0 * k, self.oy + r.y - self.scroll + (r.h - fh) / 2.0);
        let ww = r.w - 18.0 * k;
        let visible = wy >= self.view.y && wy + fh <= self.view.bottom() && self.view.w > 0.0;
        if !self.mem.edits.contains_key(&id) {
            let ctrl = self.mem.next_ctrl;
            self.mem.next_ctrl += 1;
            let class = wide("EDIT");
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(class.as_ptr()),
                    PCWSTR::null(),
                    WINDOW_STYLE(WS_CHILD.0 | WS_TABSTOP.0 | 0x0080 /* ES_AUTOHSCROLL */),
                    0,
                    0,
                    10,
                    10,
                    self.mem.parent,
                    HMENU(ctrl as usize as _),
                    HINSTANCE::default(),
                    None,
                )
            }
            .unwrap_or_default();
            unsafe {
                SendMessageW(hwnd, WM_SETFONT, WPARAM(self.mem.edit_font.0 as usize), LPARAM(1));
            }
            self.mem.edit_ids.insert(ctrl, id);
            self.mem.edits.insert(id, Edit { hwnd, text: String::new(), changed: false, bind: !bind, used: false });
        }
        let mut changed = false;
        let mut set: Option<String> = None;
        {
            let e = self.mem.edits.get_mut(&id).expect("edit");
            e.used = true;
            if e.bind != bind {
                e.bind = bind;
                e.changed = false;
                set = Some(value.clone());
            } else if e.changed {
                e.changed = false;
                *value = e.text.clone();
                changed = true;
            } else if !focused && e.text != *value {
                set = Some(value.clone());
            }
        }
        let hwnd = self.mem.edits[&id].hwnd;
        if let Some(s) = set {
            self.mem.setting_text = true;
            let w = wide(&s);
            unsafe {
                let _ = SetWindowTextW(hwnd, PCWSTR(w.as_ptr()));
            }
            self.mem.setting_text = false;
            self.mem.edits.get_mut(&id).expect("edit").text = s;
        }
        let hint = value.is_empty() && !focused && !placeholder.is_empty();
        let mut show = visible;
        if hint {
            self.text(r.inset(9.0 * k, 0.0), placeholder, F::Body, t::FAINT, 0);
            let wake = self.interact(id ^ 0xED17, r).clicked;
            show = visible && wake;
            if wake {
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
                }
            }
        }
        let visible = show;
        unsafe {
            if visible {
                let _ = SetWindowPos(hwnd, HWND::default(), wx.round() as i32, wy.round() as i32, ww as i32, fh as i32, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            } else {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        changed
    }

    /// A coloured banner with a message and buttons. Returns the button clicked.
    pub fn banner(&mut self, id: u64, bg: Rgba, title: &str, msg: &str, buttons: &[(&str, Style)]) -> Option<usize> {
        let k = self.k();
        let pad = 16.0 * k;
        let lines = self.mem.wrap(msg, F::Small, self.w - 2.0 * pad);
        let lh = self.line_h(F::Small);
        let h = pad + 22.0 * k + lines.len() as f32 * lh + if buttons.is_empty() { 0.0 } else { 12.0 * k + t::CONTROL_H * k } + pad;
        let r = R::new(self.x, self.y, self.w, h);
        self.y += h + 12.0 * k;
        self.fill(r, t::RADIUS * k, bg);
        self.text(R::new(r.x + pad, r.y + pad, r.w - 2.0 * pad, 20.0 * k), title, F::Strong, t::TEXT, 0);
        for (i, l) in lines.iter().enumerate() {
            self.text(R::new(r.x + pad, r.y + pad + 22.0 * k + i as f32 * lh, r.w - 2.0 * pad, lh), l, F::Small, t::MUTED, 0);
        }
        let mut x = r.x + pad;
        let by = r.bottom() - pad - t::CONTROL_H * k;
        let mut hit = None;
        for (i, (b, s)) in buttons.iter().enumerate() {
            let w = self.button_w(b);
            if self.button(id2("bn", i) ^ id, R::new(x, by, w, t::CONTROL_H * k), b, *s) {
                hit = Some(i);
            }
            x += w + 8.0 * k;
        }
        hit
    }
}
