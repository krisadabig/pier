//! Every colour, size and animation time the settings window uses, in one place (like Arke's theme).
//! Sizes are in logical pixels (100 % scaling); multiply by the window's scale.

pub type Rgba = (u8, u8, u8, f32);

pub const WINDOW: Rgba = (28, 28, 32, 1.0);
pub const SIDEBAR: Rgba = (22, 22, 26, 1.0);
pub const CARD: Rgba = (255, 255, 255, 0.045);
pub const CARD_HOVER: Rgba = (255, 255, 255, 0.075);
pub const LINE: Rgba = (255, 255, 255, 0.08);
pub const FIELD: Rgba = (43, 43, 47, 1.0);
pub const TEXT: Rgba = (242, 242, 246, 1.0);
pub const MUTED: Rgba = (162, 162, 172, 1.0);
pub const FAINT: Rgba = (120, 120, 130, 1.0);
pub const ACCENT: Rgba = (92, 152, 255, 1.0);
pub const ACCENT_TEXT: Rgba = (255, 255, 255, 1.0);
pub const LINK: Rgba = (120, 176, 255, 1.0);
pub const DANGER: Rgba = (255, 110, 110, 1.0);
pub const WARN_BG: Rgba = (255, 110, 110, 0.12);
pub const OK_BG: Rgba = (92, 152, 255, 0.12);
pub const KNOB_OFF: Rgba = (200, 200, 208, 1.0);

/// Window background as a COLORREF-style (r, g, b) for the title bar and text boxes.
pub const WINDOW_RGB: (u8, u8, u8) = (28, 28, 32);
pub const FIELD_RGB: (u8, u8, u8) = (43, 43, 47);

pub const WIN_W: f32 = 920.0;
pub const WIN_H: f32 = 640.0;
pub const SIDEBAR_W: f32 = 232.0;
pub const PAD: f32 = 28.0;
pub const GAP: f32 = 4.0;
pub const RADIUS: f32 = 8.0;
pub const ROW_H: f32 = 52.0;
pub const ROW_H_DESC: f32 = 68.0;
pub const CONTROL_H: f32 = 32.0;
pub const NAV_H: f32 = 38.0;
pub const MAX_CONTENT_W: f32 = 720.0;

/// Animation times in seconds.
pub const FAST: f32 = 0.12;

pub fn lerp(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2), a.3 + (b.3 - a.3) * t)
}

pub fn alpha(c: Rgba, a: f32) -> Rgba {
    (c.0, c.1, c.2, c.3 * a)
}
