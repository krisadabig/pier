//! File thumbnails made in a short-lived helper process (`pier.exe --thumbs <size>`).
//!
//! Making thumbnails loads Windows' thumbnail add-ons (for zip, exe, video files...) into the
//! process, and they stay loaded, holding tens of MB. A helper that exits afterwards takes
//! them with it, so Pier itself stays small.
//!
//! Protocol: the parent writes one path per line to the helper's stdin and closes it. For each
//! path the helper writes `width: u32`, `height: u32` (little-endian), then `width * height * 4`
//! bytes of premultiplied RGBA; `0, 0` means no picture.

use crate::icons::shell_image;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;
use tiny_skia::{IntSize, Pixmap};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// A stuck thumbnail add-on must not freeze Pier: give up after this.
const TIMEOUT: Duration = Duration::from_secs(8);
const MAX_SIDE: u32 = 1024;

/// A thumbnail, or the file's icon when there's no thumbnail.
fn picture(path: &str, px: i32) -> Option<Pixmap> {
    shell_image(path, px, true).or_else(|| shell_image(path, px, false))
}

/// Runs in the helper process: reads paths from stdin, writes pictures to stdout.
pub fn run_helper(px: i32) {
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return;
    }
    let out = std::io::stdout();
    let mut out = std::io::BufWriter::new(out.lock());
    for path in input.lines().filter(|l| !l.is_empty()) {
        let pm = picture(path, px);
        let (w, h, data) = match &pm {
            Some(p) => (p.width(), p.height(), p.data()),
            None => (0, 0, &[][..]),
        };
        if out.write_all(&w.to_le_bytes()).and_then(|_| out.write_all(&h.to_le_bytes())).and_then(|_| out.write_all(data)).is_err() {
            return;
        }
    }
    let _ = out.flush();
}

fn parse(bytes: &[u8], n: usize) -> Vec<Option<Pixmap>> {
    let mut v = Vec::with_capacity(n);
    let mut at = 0usize;
    let u32_at = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    while v.len() < n {
        let (Some(w), Some(h)) = (u32_at(at), u32_at(at + 4)) else { break };
        at += 8;
        if w == 0 || h == 0 {
            v.push(None);
            continue;
        }
        if w > MAX_SIDE || h > MAX_SIDE {
            break;
        }
        let len = (w * h * 4) as usize;
        let Some(data) = bytes.get(at..at + len) else { break };
        at += len;
        v.push(IntSize::from_wh(w, h).and_then(|s| Pixmap::from_vec(data.to_vec(), s)));
    }
    v.resize_with(n, || None);
    v
}

fn from_helper(paths: &[String], px: i32) -> Option<Vec<Option<Pixmap>>> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe().ok()?;
    let mut child = Command::new(exe)
        .args(["--thumbs", &px.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    // The helper reads all paths before writing anything, so this can't deadlock.
    {
        let mut stdin = child.stdin.take()?;
        let list: String = paths.iter().map(|p| format!("{p}\n")).collect();
        stdin.write_all(list.as_bytes()).ok()?;
    }
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    match rx.recv_timeout(TIMEOUT) {
        Ok(bytes) => {
            let _ = child.wait();
            Some(parse(&bytes, paths.len()))
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            crate::util::log("thumbnail helper timed out");
            None
        }
    }
}

/// Pictures for `paths`, in order. Uses the helper; if it can't run or times out, plain file icons.
pub fn fetch(paths: &[String], px: i32) -> Vec<Option<Pixmap>> {
    if paths.is_empty() {
        return Vec::new();
    }
    from_helper(paths, px).unwrap_or_else(|| paths.iter().map(|p| shell_image(p, px, false)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_pictures_and_gaps() {
        let mut bytes = Vec::new();
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        bytes.extend([10, 20, 30, 255, 1, 2, 3, 255]);
        bytes.extend(0u32.to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        let v = parse(&bytes, 3);
        assert_eq!(v.len(), 3);
        let p = v[0].as_ref().unwrap();
        assert_eq!((p.width(), p.height()), (2, 1));
        assert_eq!(&p.data()[..4], &[10, 20, 30, 255]);
        assert!(v[1].is_none());
        assert!(v[2].is_none(), "missing data reads as no picture");
    }

    #[test]
    fn cut_off_data_is_not_used() {
        let mut bytes = Vec::new();
        bytes.extend(4u32.to_le_bytes());
        bytes.extend(4u32.to_le_bytes());
        bytes.extend([0u8; 10]);
        assert!(parse(&bytes, 1)[0].is_none());
    }
}
