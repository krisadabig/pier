//! Windows' own Open dialogs for picking a file or a folder.

use crate::util::wide;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::core::PCWSTR;

/// Asks for a file. `filters`: (label, pattern) pairs such as ("Images", "*.png;*.ico").
pub fn pick_file(owner: HWND, title: &str, filters: &[(&str, &str)]) -> Option<String> {
    pick(owner, title, filters, false)
}

pub fn pick_folder(owner: HWND, title: &str) -> Option<String> {
    pick(owner, title, &[], true)
}

fn pick(owner: HWND, title: &str, filters: &[(&str, &str)], folder: bool) -> Option<String> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let t = wide(title);
        let _ = dlg.SetTitle(PCWSTR(t.as_ptr()));
        let mut opts = dlg.GetOptions().ok()? | FOS_FORCEFILESYSTEM;
        if folder {
            opts |= FOS_PICKFOLDERS;
        } else {
            // Return a shortcut itself, not where it points, so the pie shows its name and icon.
            opts |= FOS_NODEREFERENCELINKS;
        }
        let _ = dlg.SetOptions(opts);
        let names: Vec<(Vec<u16>, Vec<u16>)> = filters.iter().map(|(l, p)| (wide(l), wide(p))).collect();
        let specs: Vec<COMDLG_FILTERSPEC> =
            names.iter().map(|(l, p)| COMDLG_FILTERSPEC { pszName: PCWSTR(l.as_ptr()), pszSpec: PCWSTR(p.as_ptr()) }).collect();
        if !specs.is_empty() {
            let _ = dlg.SetFileTypes(&specs);
        }
        dlg.Show(owner).ok()?;
        let item = dlg.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}
