//! Small Windows helpers shared by Pier and its settings window.

use crate::util::wide;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use windows::core::PCWSTR;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Window class of the running Pier (kept from the dock days so old builds still find it).
pub const PIER_CLASS: &str = "PierDock";
/// Window class of the settings window.
pub const SETTINGS_CLASS: &str = "PierSettings";

pub fn downloads_folder() -> String {
    unsafe {
        match SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, HANDLE::default()) {
            Ok(p) => {
                let s = p.to_string().unwrap_or_default();
                windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
                s
            }
            Err(_) => std::env::var("USERPROFILE").map(|u| format!(r"{u}\Downloads")).unwrap_or_default(),
        }
    }
}

/// The app Windows opens folders with when it isn't File Explorer (an app such as Arke can make
/// itself the default), or None for File Explorer. Read each time, so a change applies at once.
pub fn folder_app() -> Option<String> {
    let k = wide(r"Folder\shell\open\command");
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let ok = unsafe {
        RegGetValueW(HKEY_CLASSES_ROOT, PCWSTR(k.as_ptr()), PCWSTR::null(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut len))
    } == ERROR_SUCCESS;
    if !ok {
        return None;
    }
    other_than_explorer(&crate::util::from_wide(&buf))
}

/// The program a Folder\open command line (`"C:\…\arke.exe" "%1"`) starts, unless it's Explorer.
fn other_than_explorer(cmd: &str) -> Option<String> {
    let cmd = cmd.trim_start();
    let exe = match cmd.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(""),
        None => cmd.split_whitespace().next().unwrap_or(""),
    };
    let name = std::path::Path::new(exe).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    (!exe.is_empty() && name != "explorer.exe").then(|| exe.to_string())
}

/// True when `exe` runs from a temporary copy an archive tool made under `temp`: Explorer's
/// "Temp1_Pier-0.1.0.zip" folders, 7-Zip's "7zO…" and WinRAR's "Rar$EX…".
pub fn inside_archive(exe: &std::path::Path, temp: &std::path::Path) -> bool {
    let Ok(rest) = exe.strip_prefix(temp) else { return false };
    rest.components().any(|c| {
        let n = c.as_os_str().to_string_lossy().to_lowercase();
        n.ends_with(".zip") || n.starts_with("7zo") || n.starts_with("rar$")
    })
}

/// Takes the named lock that lets only one Pier run, trying for up to `wait_ms` while another
/// process holds it. Keep the handle while running; Windows lets go of it when the process ends.
pub fn take_lock(name: &str, wait_ms: u64) -> Option<HANDLE> {
    use windows::Win32::System::Threading::CreateMutexW;
    let name = wide(name);
    let mut waited = 0;
    loop {
        let h = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }.ok()?;
        if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            return Some(h);
        }
        unsafe {
            let _ = CloseHandle(h);
        }
        if waited >= wait_ms {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        waited += 100;
    }
}

pub fn autostart_enabled() -> bool {
    let k = wide(RUN_KEY);
    let v = wide("Pier");
    unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
}

/// After the Pier folder moved: point Start with Windows at this copy, if the copy it named is
/// gone. A second copy that still exists (a test build) keeps its own setting.
pub fn fix_moved_autostart() {
    let k = wide(RUN_KEY);
    let v = wide("Pier");
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let ok = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut len))
    } == ERROR_SUCCESS;
    let target = crate::util::from_wide(&buf);
    if ok && !std::path::Path::new(target.trim().trim_matches('"')).exists() {
        set_autostart(true);
    }
}

pub fn set_autostart(on: bool) {
    let k = wide(RUN_KEY);
    let v = wide("Pier");
    unsafe {
        if on {
            let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            let data = wide(&format!("\"{exe}\""));
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(k.as_ptr()),
                PCWSTR(v.as_ptr()),
                REG_SZ.0,
                Some(data.as_ptr() as *const _),
                (data.len() * 2) as u32,
            );
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()));
        }
    }
}

/// The running Pier's window, if any.
pub fn pier_window() -> Option<HWND> {
    find_window(PIER_CLASS)
}

pub fn find_window(class: &str) -> Option<HWND> {
    let c = wide(class);
    let h = unsafe { windows::Win32::UI::WindowsAndMessaging::FindWindowW(PCWSTR(c.as_ptr()), PCWSTR::null()) }.ok()?;
    (!h.is_invalid()).then_some(h)
}

/// Opens the settings window (its own process), at `page` if given.
pub fn open_settings(page: Option<&str>) {
    let Ok(exe) = std::env::current_exe() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--settings");
    if let Some(p) = page {
        cmd.arg(p);
    }
    let _ = cmd.spawn();
}

/// Messages the running Pier understands (posted by a second `pier.exe` or the settings window).
pub const WM_APP_SHOW: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;
/// Settings or state changed on disk: read them again.
pub const WM_APP_RELOAD: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 2;
/// The background update check finished.
pub const WM_APP_UPDATE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 3;

/// Asks the running Pier to read its settings again.
pub fn tell_pier_to_reload() {
    if let Some(h) = pier_window() {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(h, WM_APP_RELOAD, WPARAM(0), LPARAM(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{inside_archive, other_than_explorer, take_lock};
    use std::path::Path;
    use windows::Win32::Foundation::CloseHandle;

    #[test]
    fn lock_is_taken_once_and_can_be_waited_for() {
        let name = format!("Local\\PierTest.Lock.{}", std::process::id());
        let first = take_lock(&name, 0).expect("free lock");
        assert!(take_lock(&name, 0).is_none(), "a second Pier must not start");
        assert!(take_lock(&name, 300).is_none(), "held throughout: waiting gives up");
        // Let go of it while a new Pier is waiting, as the old version does when it exits.
        let raw = first.0 as usize;
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            unsafe { CloseHandle(windows::Win32::Foundation::HANDLE(raw as _)) }.unwrap();
        });
        let second = take_lock(&name, 3000).expect("taken once released");
        releaser.join().unwrap();
        unsafe { CloseHandle(second) }.unwrap();
    }

    #[test]
    fn knows_when_it_runs_from_inside_a_zip() {
        let temp = Path::new(r"C:\Users\u\AppData\Local\Temp");
        assert!(inside_archive(Path::new(r"C:\Users\u\AppData\Local\Temp\Temp1_Pier-0.2.0.zip\Pier\pier.exe"), temp));
        assert!(inside_archive(Path::new(r"C:\Users\u\AppData\Local\Temp\7zO8A1B\pier.exe"), temp));
        assert!(!inside_archive(Path::new(r"C:\Users\u\AppData\Local\Temp\pier-target\release\pier.exe"), temp));
        assert!(!inside_archive(Path::new(r"C:\Tools\Pier.zip\pier.exe"), temp));
        assert!(!inside_archive(Path::new(r"C:\Tools\Pier\pier.exe"), temp));
    }

    #[test]
    fn reads_which_app_opens_folders() {
        let arke = r"C:\Program Files\Arke\arke.exe";
        assert_eq!(other_than_explorer(r#""C:\Program Files\Arke\arke.exe" "%1""#).as_deref(), Some(arke));
        assert_eq!(other_than_explorer(r"C:\Tools\fm.exe %1").as_deref(), Some(r"C:\Tools\fm.exe"));
        assert_eq!(other_than_explorer(r"C:\WINDOWS\Explorer.exe"), None);
        assert_eq!(other_than_explorer(r#""C:\Windows\explorer.exe" /idlist,%I,%L"#), None);
        assert_eq!(other_than_explorer(""), None);
    }
}
