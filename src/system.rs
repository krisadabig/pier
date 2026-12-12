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
/// After an in-app update, keeps the version shown in Settings → Apps right. No-op when Pier
/// wasn't installed by the installer (no Uninstall key).
pub fn sync_installed_version(version: &str) {
    let k = wide(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Pier");
    let name = wide("DisplayVersion");
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_SZ, None, None, None) != ERROR_SUCCESS {
            return;
        }
        let data = wide(version);
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(name.as_ptr()), REG_SZ.0, Some(data.as_ptr() as *const _), (data.len() * 2) as u32);
    }
}

pub fn autostart_enabled() -> bool {
    let k = wide(RUN_KEY);
    let v = wide("Pier");
    unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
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
    use super::other_than_explorer;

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
