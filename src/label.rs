//! The small name label shown above a hovered icon.

use crate::util::wide;
use std::cell::RefCell;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

struct Label {
    hwnd: HWND,
    text: String,
    dpi: u32,
    font: HFONT,
    rect: RECT,
}

thread_local! {
    static LABEL: RefCell<Option<Label>> = const { RefCell::new(None) };
}

pub fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

pub fn make_font(dpi: u32, pt: i32, bold: bool) -> HFONT {
    let face = wide("Segoe UI");
    unsafe {
        CreateFontW(
            -(pt * dpi as i32 / 72),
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
            CLEARTYPE_QUALITY.0 as u32,
            0,
            PCWSTR(face.as_ptr()),
        )
    }
}

/// Rounded corners and dark frame on Windows 11 (ignored elsewhere).
pub fn round_corners(hwnd: HWND, small: bool) {
    unsafe {
        let pref: u32 = if small { 3 } else { 2 };
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(33), &pref as *const _ as *const _, 4);
        let dark: u32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(20), &dark as *const _ as *const _, 4);
    }
}

pub fn create(hinst: HINSTANCE) -> HWND {
    unsafe {
        let class = wide("PierLabel");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: PCWSTR(class.as_ptr()),
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            PCWSTR(class.as_ptr()),
            PCWSTR::null(),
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
        round_corners(hwnd, true);
        LABEL.with(|l| {
            *l.borrow_mut() = Some(Label { hwnd, text: String::new(), dpi: 0, font: HFONT::default(), rect: RECT::default() })
        });
        hwnd
    }
}

/// Where a label goes, in screen pixels.
pub enum Place {
    /// Centred on `cx`, with its bottom edge at `bottom`.
    Above { cx: i32, bottom: i32 },
    /// Vertically centred on `cy`, ending at `x` (`to_left`) or starting at it.
    Beside { x: i32, cy: i32, to_left: bool },
}

/// Shows `text` centred on `cx`, with its bottom edge at `bottom` (screen pixels).
pub fn show(text: &str, cx: i32, bottom: i32, dpi: u32) {
    show_at(text, Place::Above { cx, bottom }, dpi);
}

pub fn show_at(text: &str, place: Place, dpi: u32) {
    LABEL.with(|l| {
        let Ok(mut guard) = l.try_borrow_mut() else { return };
        let Some(lb) = guard.as_mut() else { return };
        unsafe {
            if lb.dpi != dpi {
                if !lb.font.is_invalid() {
                    let _ = DeleteObject(lb.font);
                }
                lb.font = make_font(dpi, 9, false);
                lb.dpi = dpi;
            }
            let hdc = GetDC(lb.hwnd);
            let old = SelectObject(hdc, lb.font);
            let w: Vec<u16> = text.encode_utf16().collect();
            let mut sz = SIZE::default();
            let _ = GetTextExtentPoint32W(hdc, &w, &mut sz);
            SelectObject(hdc, old);
            ReleaseDC(lb.hwnd, hdc);
            let k = dpi as i32;
            let (pw, ph) = (12 * k / 96, 5 * k / 96);
            let (ww, wh) = (sz.cx + pw * 2, sz.cy + ph * 2);
            let (left, top) = match place {
                Place::Above { cx, bottom } => (cx - ww / 2, bottom - wh),
                Place::Beside { x, cy, to_left } => (if to_left { x - ww } else { x }, cy - wh / 2),
            };
            let mon = MonitorFromPoint(POINT { x: left + ww / 2, y: top + wh / 2 }, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let wa = mi.rcWork;
            let left = left.clamp(wa.left + 4, (wa.right - ww - 4).max(wa.left));
            let top = top.clamp(wa.top + 4, (wa.bottom - wh - 4).max(wa.top));
            let r = RECT { left, top, right: left + ww, bottom: top + wh };
            let changed_text = lb.text != text;
            if changed_text || lb.rect != r {
                lb.text = text.to_string();
                lb.rect = r;
                let _ = SetWindowPos(
                    lb.hwnd,
                    HWND_TOPMOST,
                    r.left,
                    r.top,
                    ww,
                    wh,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                if changed_text {
                    let _ = InvalidateRect(lb.hwnd, None, false);
                }
            }
        }
    });
}

pub fn hide() {
    LABEL.with(|l| {
        let Ok(mut guard) = l.try_borrow_mut() else { return };
        if let Some(lb) = guard.as_mut() {
            if !lb.text.is_empty() {
                lb.text.clear();
                lb.rect = RECT::default();
                unsafe {
                    let _ = ShowWindow(lb.hwnd, SW_HIDE);
                }
            }
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_NCHITTEST => LRESULT(-1), // HTTRANSPARENT
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let bg = CreateSolidBrush(rgb(40, 40, 44));
                FillRect(hdc, &rc, bg);
                let _ = DeleteObject(bg);
                LABEL.with(|l| {
                    if let Ok(guard) = l.try_borrow() {
                        if let Some(lb) = guard.as_ref() {
                            let old = SelectObject(hdc, lb.font);
                            SetBkMode(hdc, TRANSPARENT);
                            SetTextColor(hdc, rgb(240, 240, 245));
                            let mut t: Vec<u16> = lb.text.encode_utf16().collect();
                            DrawTextW(hdc, &mut t, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                            SelectObject(hdc, old);
                        }
                    }
                });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
