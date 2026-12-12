//! The open app windows the taskbar would show, grouped by program.

use crate::util::from_wide;
use std::collections::HashMap;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PWSTR;

pub struct AppWindow {
    pub hwnd: HWND,
    /// Lower-case full path of the program, used to group windows.
    pub key: String,
    /// Full path of the program as Windows reports it.
    #[allow(dead_code)]
    pub exe: String,
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    unsafe {
        let v = &mut *(lparam.0 as *mut Vec<HWND>);
        v.push(hwnd);
    }
    BOOL(1)
}

/// Top-level windows, front to back.
fn top_level_windows() -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

fn child_windows(parent: HWND) -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(parent, Some(collect), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    from_wide(&buf[..n.max(0) as usize])
}

pub fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        if GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return false;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 {
            return false;
        }
        if ex & WS_EX_NOACTIVATE.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0 {
            return false;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4).is_ok() && cloaked != 0 {
            return false;
        }
        if GetWindowTextLengthW(hwnd) == 0 {
            return false;
        }
        !matches!(
            class_name(hwnd).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "PierDock" | "PierStack" | "PierLabel"
        )
    }
}

fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

fn exe_of_pid(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(from_wide(&buf[..len as usize]))
    }
}

/// All app windows, front to back. `cache` maps process ids to program paths.
pub fn app_windows(own_pid: u32, cache: &mut HashMap<u32, String>) -> Vec<AppWindow> {
    if cache.len() > 512 {
        cache.clear();
    }
    let mut out = Vec::new();
    for hwnd in top_level_windows() {
        if !is_app_window(hwnd) {
            continue;
        }
        let mut pid = pid_of(hwnd);
        if pid == own_pid {
            continue;
        }
        let mut exe = match cache.get(&pid) {
            Some(e) => e.clone(),
            None => match exe_of_pid(pid) {
                Some(e) => {
                    cache.insert(pid, e.clone());
                    e
                }
                None => continue,
            },
        };
        // Store apps live inside ApplicationFrameHost; find the real program.
        if exe.to_ascii_lowercase().ends_with("\\applicationframehost.exe") {
            if let Some(child_pid) = child_windows(hwnd).into_iter().map(pid_of).find(|&p| p != pid) {
                if let Some(e) = exe_of_pid(child_pid) {
                    pid = child_pid;
                    cache.insert(pid, e.clone());
                    exe = e;
                }
            }
        }
        out.push(AppWindow { hwnd, key: exe.to_ascii_lowercase(), exe });
    }
    out
}

/// True when `hwnd` covers its whole monitor (a game, a video, a presentation).
pub fn is_fullscreen(hwnd: HWND) -> bool {
    unsafe {
        if hwnd.is_invalid() || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        if matches!(class_name(hwnd).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return false;
        }
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return false;
        }
        let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(hwnd, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST);
        let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO {
            cbSize: size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32,
            ..Default::default()
        };
        if !windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}
