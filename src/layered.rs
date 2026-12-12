//! Drawing into see-through (layered) windows, and Windows text on top of tiny-skia pixmaps.

use tiny_skia::Pixmap;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::PCWSTR;

/// Off-screen 32-bit bitmap, zero-filled when made.
pub struct Dib {
    pub dc: HDC,
    hbm: HBITMAP,
    old: HGDIOBJ,
    pub bits: *mut u8,
    pub w: i32,
    pub h: i32,
}

impl Dib {
    pub fn new(w: i32, h: i32) -> Option<Self> {
        unsafe {
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w.max(1),
                biHeight: -h.max(1),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let hbm = CreateDIBSection(HDC::default(), &bi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0).ok()?;
            let dc = CreateCompatibleDC(HDC::default());
            let old = SelectObject(dc, hbm);
            Some(Self { dc, hbm, old, bits: bits as *mut u8, w: w.max(1), h: h.max(1) })
        }
    }

    pub fn bytes(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h * 4) as usize) }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.hbm);
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Shows `pm` in the layered window `hwnd` at screen position (`x`, `y`), faded by `alpha`.
/// `dib` is reused between calls while the size stays the same.
pub fn present(hwnd: HWND, pm: &Pixmap, dib: &mut Option<Dib>, x: i32, y: i32, alpha: f32) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    if dib.as_ref().is_none_or(|d| d.w != w || d.h != h) {
        *dib = Dib::new(w, h);
    }
    let Some(d) = dib.as_mut() else { return };
    for (o, s) in d.bytes().chunks_exact_mut(4).zip(pm.data().chunks_exact(4)) {
        o[0] = s[2];
        o[1] = s[1];
        o[2] = s[0];
        o[3] = s[3];
    }
    unsafe {
        let screen = GetDC(HWND::default());
        let pos = POINT { x, y };
        let size = SIZE { cx: w, cy: h };
        let src = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (alpha.clamp(0.0, 1.0) * 255.0) as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(hwnd, screen, Some(&pos), Some(&size), d.dc, Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
        ReleaseDC(HWND::default(), screen);
    }
}

/// A Segoe UI font with grey (not ClearType) smoothing, so text can be used as a see-through mask.
pub fn font(dpi: u32, pt: f32, bold: bool) -> HFONT {
    font_face(dpi, pt, bold, "Segoe UI")
}

/// Like `font`, in another typeface (for example "Segoe Fluent Icons" for symbols).
pub fn font_face(dpi: u32, pt: f32, bold: bool, face: &str) -> HFONT {
    let face: Vec<u16> = face.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        CreateFontW(
            -((pt * dpi as f32 / 72.0).round() as i32),
            0,
            0,
            0,
            if bold { 600 } else { 400 },
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            ANTIALIASED_QUALITY.0 as u32,
            0,
            PCWSTR(face.as_ptr()),
        )
    }
}

/// Width and height of `text` in `font`.
pub fn measure(text: &str, font: HFONT) -> (i32, i32) {
    let w: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let dc = CreateCompatibleDC(HDC::default());
        let old = SelectObject(dc, font);
        let mut sz = SIZE::default();
        let _ = GetTextExtentPoint32W(dc, &w, &mut sz);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        (sz.cx, sz.cy)
    }
}

pub enum Align {
    Left,
    Center,
    Right,
}

/// `text` drawn in `color` (r, g, b, alpha) into a `w` x `h` transparent pixmap,
/// vertically centred, cut off with "..." when too long.
pub fn text(text: &str, font: HFONT, w: i32, h: i32, color: (u8, u8, u8, f32), align: Align) -> Option<Pixmap> {
    let mut dib = Dib::new(w, h)?;
    unsafe {
        let old = SelectObject(dib.dc, font);
        SetBkMode(dib.dc, TRANSPARENT);
        SetTextColor(dib.dc, COLORREF(0x00ff_ffff));
        let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
        let mut t: Vec<u16> = text.encode_utf16().collect();
        let a = match align {
            Align::Left => DT_LEFT,
            Align::Center => DT_CENTER,
            Align::Right => DT_RIGHT,
        };
        DrawTextW(dib.dc, &mut t, &mut r, a | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
        let _ = GdiFlush();
        SelectObject(dib.dc, old);
    }
    let mut pm = Pixmap::new(w as u32, h as u32)?;
    let (cr, cg, cb, ca) = color;
    for (o, s) in pm.data_mut().chunks_exact_mut(4).zip(dib.bytes().chunks_exact(4)) {
        // White text on black: brightness is how much of the pixel the text covers.
        let cov = s[0].max(s[1]).max(s[2]) as f32 / 255.0 * ca.clamp(0.0, 1.0);
        o[0] = (cr as f32 * cov) as u8;
        o[1] = (cg as f32 * cov) as u8;
        o[2] = (cb as f32 * cov) as u8;
        o[3] = (255.0 * cov) as u8;
    }
    Some(pm)
}
