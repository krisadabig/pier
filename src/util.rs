use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

/// NUL-terminated UTF-16 copy of `s`.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// String from a (possibly NUL-terminated) UTF-16 buffer.
pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

pub fn lo_word(v: isize) -> i32 {
    (v & 0xffff) as u16 as i16 as i32
}

pub fn hi_word(v: isize) -> i32 {
    ((v >> 16) & 0xffff) as u16 as i16 as i32
}

/// Quote one command-line argument the way CommandLineToArgvW reads it back.
pub fn quote_arg(s: &str) -> String {
    if !s.is_empty() && !s.contains([' ', '\t', '"']) {
        return s.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in s.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// ShellExecute "open" with optional parameters. Returns true on success.
pub fn shell_open(file: &str, params: Option<&str>) -> bool {
    let f = wide(file);
    let p = params.map(wide);
    let r = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(wide("open").as_ptr()),
            PCWSTR(f.as_ptr()),
            p.as_ref().map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    r.0 as isize > 32
}

#[allow(dead_code)] // Move and Copy return with file drops on the button (planned).
pub enum FileOp {
    /// Send to the Recycle Bin (warns before deleting anything that can't be recycled).
    Recycle,
    Move(String),
    Copy(String),
}

/// Runs a shell file operation with Windows' own progress and undo support.
pub fn file_op(owner: HWND, op: FileOp, files: &[String]) -> bool {
    use windows::Win32::UI::Shell::*;
    if files.is_empty() {
        return false;
    }
    let mut from: Vec<u16> = Vec::new();
    for f in files {
        from.extend(f.encode_utf16());
        from.push(0);
    }
    from.push(0);
    let (func, flags, to) = match op {
        FileOp::Recycle => (FO_DELETE, FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0, None),
        FileOp::Move(d) => (FO_MOVE, FOF_ALLOWUNDO.0, Some(d)),
        FileOp::Copy(d) => (FO_COPY, FOF_ALLOWUNDO.0, Some(d)),
    };
    let to_w: Option<Vec<u16>> = to.map(|t| t.encode_utf16().chain([0, 0]).collect());
    let mut s = SHFILEOPSTRUCTW {
        hwnd: owner,
        wFunc: func,
        pFrom: PCWSTR(from.as_ptr()),
        pTo: to_w.as_ref().map_or(PCWSTR::null(), |t| PCWSTR(t.as_ptr())),
        fFlags: flags as u16,
        ..Default::default()
    };
    unsafe { SHFileOperationW(&mut s) == 0 }
}

/// Opens a folder in the configured file manager, or Windows' default.
pub fn open_folder(dir: &str, file_manager: Option<&str>) {
    match file_manager.filter(|f| !f.trim().is_empty()) {
        Some(fm) => {
            shell_open(fm, Some(&quote_arg(dir)));
        }
        None => {
            // "File Explorer" means Explorer itself, even when another app (Arke) is Windows'
            // default for folders.
            shell_open("explorer.exe", Some(&quote_arg(dir)));
        }
    }
}

/// Shows a file selected in its folder (in the configured file manager, just its folder).
pub fn show_in_folder(path: &str, file_manager: Option<&str>) {
    if let Some(fm) = file_manager.filter(|f| !f.trim().is_empty()) {
        if crate::system::opens_folders(fm) {
            select_via_shell(path);
        } else if let Some(dir) = std::path::Path::new(path).parent() {
            // No standard way to ask other file managers to select a file: just its folder.
            open_folder(&dir.to_string_lossy(), file_manager);
        }
        return;
    }
    // Not SHOpenFolderAndSelectItems: when another app is the folder handler (Arke registers
    // itself), it blocks the calling thread ~20 s waiting for an Explorer window.
    shell_open("explorer.exe", Some(&format!("/select,{}", quote_arg(path))));
}

/// Windows' "open the folder and select this file", which it passes to the program registered
/// for folders (Arke selects the file). On its own short-lived thread: the call can wait up to
/// ~20 s for a window, and must never hold up Pier.
fn select_via_shell(path: &str) {
    let path = path.to_string();
    std::thread::spawn(move || unsafe {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
        use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let w = wide(&path);
        let pidl = ILCreateFromPathW(PCWSTR(w.as_ptr()));
        if !pidl.is_null() {
            let r = SHOpenFolderAndSelectItems(pidl, None, 0);
            log(&format!("show in folder via the shell: {r:?}"));
            ILFree(Some(pidl));
        }
        CoUninitialize();
    });
}

pub fn file_stem(path: &str) -> String {
    std::path::Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// Not exported by this version of the windows crate.
pub const WM_MOUSELEAVE: u32 = 0x02A3;

/// Appends a line to %TEMP%\pier.log when PIER_LOG is set (debugging aid).
pub fn log(msg: &str) {
    if std::env::var_os("PIER_LOG").is_none() {
        return;
    }
    use std::io::Write;
    let path = std::env::temp_dir().join("pier.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() % 100_000).unwrap_or(0);
        let _ = writeln!(f, "{t:>6} {msg}");
    }
}
