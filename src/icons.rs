//! Loading icons and thumbnails from the Windows shell into tiny-skia pixmaps.

use crate::util::{file_stem, from_wide, wide};
use tiny_skia::{IntSize, Pixmap};
use windows::Win32::Foundation::{HWND, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, IPersistFile, STGM_READ};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
use windows::core::{Interface, PCWSTR};

/// Icon (or, with `thumbnail`, a picture of the contents) of a file or folder.
pub fn shell_image(path: &str, size: i32, thumbnail: bool) -> Option<Pixmap> {
    unsafe {
        let w = wide(path);
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let flags = if thumbnail { SIIGBF_RESIZETOFIT } else { SIIGBF(SIIGBF_ICONONLY.0 | SIIGBF_BIGGERSIZEOK.0) };
        let hbm = factory.GetImage(SIZE { cx: size, cy: size }, flags).ok()?;
        let pm = hbitmap_to_pixmap(hbm);
        let _ = DeleteObject(hbm);
        pm
    }
}

/// The Recycle Bin's empty or full icon.
pub fn trash_icon(full: bool, size: i32) -> Option<Pixmap> {
    unsafe {
        let mut sii = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
        let id = if full { SIID_RECYCLERFULL } else { SIID_RECYCLER };
        SHGetStockIconInfo(id, SHGSI_ICONLOCATION, &mut sii).ok()?;
        let mut large = HICON::default();
        SHDefExtractIconW(PCWSTR(sii.szPath.as_ptr()), sii.iIcon, 0, Some(&mut large), None, size as u32).ok().ok()?;
        let pm = hicon_to_pixmap(large);
        let _ = DestroyIcon(large);
        pm
    }
}

unsafe fn hicon_to_pixmap(icon: HICON) -> Option<Pixmap> {
    unsafe {
        let mut ii = ICONINFO::default();
        GetIconInfo(icon, &mut ii).ok()?;
        let pm = if ii.hbmColor.is_invalid() { None } else { hbitmap_to_pixmap(ii.hbmColor) };
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(ii.hbmColor);
        }
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask);
        }
        pm
    }
}

/// Copies a 32-bit HBITMAP into a premultiplied RGBA pixmap.
unsafe fn hbitmap_to_pixmap(hbm: HBITMAP) -> Option<Pixmap> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(hbm, size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let hdc = GetDC(HWND::default());
        let lines = GetDIBits(hdc, hbm, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(HWND::default(), hdc);
        if lines == 0 {
            return None;
        }
        let has_alpha = buf.chunks_exact(4).any(|p| p[3] != 0);
        let straight = has_alpha && buf.chunks_exact(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);
        for p in buf.chunks_exact_mut(4) {
            let (b, g, r) = (p[0], p[1], p[2]);
            let a = if has_alpha { p[3] } else { 255 };
            let pm = |c: u8| if straight { ((c as u16 * a as u16 + 127) / 255) as u8 } else { c };
            p[0] = pm(r);
            p[1] = pm(g);
            p[2] = pm(b);
            p[3] = a;
        }
        Pixmap::from_vec(buf, IntSize::from_wh(w as u32, h as u32)?)
    }
}


/// The file a shortcut points at, or the path itself for anything else.
pub fn resolve_target(path: &str) -> String {
    if !path.to_ascii_lowercase().ends_with(".lnk") {
        return path.to_string();
    }
    unsafe {
        let r: windows::core::Result<String> = (|| {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let pf: IPersistFile = link.cast()?;
            let w = wide(path);
            pf.Load(PCWSTR(w.as_ptr()), STGM_READ)?;
            let mut buf = [0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0)?;
            Ok(from_wide(&buf))
        })();
        match r {
            Ok(t) if !t.is_empty() => t,
            _ => path.to_string(),
        }
    }
}

/// A friendly name: the shortcut's name, or the program's description ("Brave Browser").
pub fn display_name(path: &str) -> String {
    if path.to_ascii_lowercase().ends_with(".exe") {
        if let Some(d) = file_description(path) {
            return d;
        }
    }
    file_stem(path)
}

fn file_description(path: &str) -> Option<String> {
    unsafe {
        let w = wide(path);
        let size = GetFileVersionInfoSizeW(PCWSTR(w.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(w.as_ptr()), 0, size, block.as_mut_ptr() as *mut _).ok()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let q = wide(r"\VarFileInfo\Translation");
        if !VerQueryValueW(block.as_ptr() as *const _, PCWSTR(q.as_ptr()), &mut ptr, &mut len).as_bool() || len < 4 {
            return None;
        }
        let tr = std::slice::from_raw_parts(ptr as *const u16, 2);
        let q = wide(&format!(r"\StringFileInfo\{:04x}{:04x}\FileDescription", tr[0], tr[1]));
        if !VerQueryValueW(block.as_ptr() as *const _, PCWSTR(q.as_ptr()), &mut ptr, &mut len).as_bool() || len == 0 {
            return None;
        }
        let s = from_wide(std::slice::from_raw_parts(ptr as *const u16, len as usize));
        let s = s.trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}
