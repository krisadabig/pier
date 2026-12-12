//! Updates from GitHub Releases: check, download, verify the signature, swap the exe, restart.
//!
//! Downloads go through Windows' own `curl.exe`, so Pier carries no network or TLS code.
//! Every release has `pier.exe` and `pier.exe.minisig`; the signature is checked against the
//! public key built into Pier (`keys/pier.pub`) before anything is replaced.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Where releases are published.
pub const REPO: &str = "krisadabig/pier";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const PUBLIC_KEY: &str = include_str!("../keys/pier.pub");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    exe_url: Option<String>,
    sig_url: Option<String>,
}

/// "v0.3.0" or "0.3.0" as numbers; missing parts count as 0.
fn parse_version(v: &str) -> [u32; 3] {
    let mut out = [0; 3];
    for (o, p) in out.iter_mut().zip(v.trim().trim_start_matches('v').split(['.', '-', '+'])) {
        *o = p.parse().unwrap_or(0);
    }
    out
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    parse_version(candidate) > parse_version(current)
}

/// True when this build can check signatures (a release key has been made).
pub fn can_verify() -> bool {
    minisign_verify::PublicKey::decode(PUBLIC_KEY.trim()).is_ok()
}

fn curl() -> Command {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut c = Command::new(format!(r"{root}\System32\curl.exe"));
    c.creation_flags(CREATE_NO_WINDOW);
    c.args(["--silent", "--show-error", "--fail", "--location", "--proto", "=https", "--user-agent"]);
    c.arg(format!("Pier/{VERSION}"));
    c
}

fn fetch_text(url: &str) -> Result<String, String> {
    let out = curl()
        .args(["--max-time", "20", "--header", "Accept: application/vnd.github+json", url])
        .output()
        .map_err(|e| format!("couldn't run curl: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(if err.contains("404") {
            "no releases found (the repository may be private or have none yet)".into()
        } else if err.trim().is_empty() {
            "couldn't reach GitHub".into()
        } else {
            err.trim().to_string()
        });
    }
    String::from_utf8(out.stdout).map_err(|e| e.to_string())
}

fn download(url: &str, to: &Path) -> Result<(), String> {
    let out = curl()
        .args(["--max-time", "300", "--output"])
        .arg(to)
        .arg(url)
        .output()
        .map_err(|e| format!("couldn't run curl: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(format!("download failed: {}", String::from_utf8_lossy(&out.stderr).trim())) }
}

fn parse_release(json: &str) -> Result<Release, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let version = v["tag_name"].as_str().ok_or("the release has no version tag")?.trim_start_matches('v').to_string();
    let notes = v["body"].as_str().unwrap_or("").replace("\r\n", "\n");
    let asset = |name: &str| {
        v["assets"].as_array().and_then(|a| {
            a.iter().find(|x| x["name"].as_str() == Some(name)).and_then(|x| x["browser_download_url"].as_str()).map(String::from)
        })
    };
    Ok(Release { version, notes, exe_url: asset("pier.exe"), sig_url: asset("pier.exe.minisig") })
}

/// The latest release, and whether it is newer than this Pier.
pub fn check() -> Result<(Release, bool), String> {
    let r = parse_release(&fetch_text(&format!("https://api.github.com/repos/{REPO}/releases/latest"))?)?;
    let newer = is_newer(&r.version, VERSION);
    Ok((r, newer))
}

/// Checks the downloaded `file` against its signature, the built-in key and the `version` the
/// release claims to be.
fn verify(file: &Path, sig: &Path, version: &str) -> Result<(), String> {
    let sig_text = std::fs::read_to_string(sig).map_err(|e| e.to_string())?;
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    verify_with(PUBLIC_KEY, &bytes, &sig_text, version)
}

fn verify_with(public_key: &str, data: &[u8], sig: &str, version: &str) -> Result<(), String> {
    let pk = minisign_verify::PublicKey::decode(public_key.trim()).map_err(|_| "this Pier has no release key to check updates with")?;
    let sig = minisign_verify::Signature::decode(sig).map_err(|_| "the update's signature is unreadable")?;
    pk.verify(data, &sig, false).map_err(|_| "the update's signature doesn't match: not installed")?;
    // The signed comment is covered by the signature, so it can't be edited to match.
    if !signed_for(sig.trusted_comment(), version) {
        return Err(format!("the update is signed as a different version than {version}: not installed"));
    }
    Ok(())
}

/// Whether a signed comment (as written by tools/pier-release: "file:pier.exe version:0.2.0")
/// names pier.exe and exactly `version`. Stops an older signed pier.exe being published as new.
fn signed_for(comment: &str, version: &str) -> bool {
    let field = |key: &str| comment.split_whitespace().find_map(|p| p.strip_prefix(key));
    field("file:").is_some_and(|f| f.eq_ignore_ascii_case("pier.exe")) && field("version:") == Some(version.trim_start_matches('v'))
}

fn wait_for(cond: impl Fn() -> bool, secs: u64) -> bool {
    for _ in 0..secs * 10 {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    cond()
}

/// Downloads, checks and installs `r`, then starts the new Pier. `status` is told each step.
/// If the new Pier doesn't start, the old one is put back and started again.
pub fn install(r: &Release, status: &dyn Fn(&str)) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("no folder")?.to_path_buf();
    let (Some(exe_url), Some(sig_url)) = (&r.exe_url, &r.sig_url) else {
        return Err("this release has no signed pier.exe".into());
    };
    let new = dir.join("pier.new.exe");
    let sig = dir.join("pier.new.exe.minisig");
    status("Downloading…");
    download(exe_url, &new)?;
    download(sig_url, &sig)?;
    status("Checking signature…");
    if let Err(e) = verify(&new, &sig, &r.version) {
        let _ = std::fs::remove_file(&new);
        let _ = std::fs::remove_file(&sig);
        return Err(e);
    }
    let _ = std::fs::remove_file(&sig);
    status("Installing…");
    swap(&exe, &new)
}

/// The process that owns window `h`.
fn window_pid(h: windows::Win32::Foundation::HWND) -> u32 {
    let mut pid = 0;
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// Asks the running Pier to quit and waits until its process has ended, not just its window:
/// until then it still holds the one-Pier-at-a-time lock and the new version couldn't start.
fn close_running_pier() -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, LPARAM, WAIT_OBJECT_0, WPARAM};
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    let Some(h) = crate::system::pier_window() else { return Ok(()) };
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, window_pid(h)).ok();
        let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        let Some(p) = process else {
            // Can't watch the process: fall back to watching its window.
            return if wait_for(|| crate::system::pier_window().is_none(), 5) { Ok(()) } else { Err("Pier didn't close, so the update wasn't installed".into()) };
        };
        let ended = WaitForSingleObject(p, 5000) == WAIT_OBJECT_0;
        let _ = CloseHandle(p);
        if ended { Ok(()) } else { Err("Pier didn't close, so the update wasn't installed".into()) }
    }
}

fn swap(exe: &Path, new: &Path) -> Result<(), String> {
    use crate::system::pier_window;

    if let Err(e) = close_running_pier() {
        let _ = std::fs::remove_file(new);
        return Err(e);
    }
    let old = old_path(exe);
    let _ = std::fs::remove_file(&old);
    // A running exe can be renamed (not deleted), so this works while the settings window runs from it.
    std::fs::rename(exe, &old).map_err(|e| format!("couldn't move the old version aside: {e}"))?;
    if let Err(e) = std::fs::rename(new, exe) {
        let _ = std::fs::rename(&old, exe);
        restart(exe);
        return Err(format!("couldn't put the new version in place: {e}"));
    }
    // Started only if the new version's own window shows up (not some other Pier's).
    if let Ok(mut child) = Command::new(exe).arg("--updated").spawn() {
        if wait_for(|| pier_window().is_some_and(|h| window_pid(h) == child.id()), 8) {
            return Ok(());
        }
        // Stuck without a window: it would keep the lock and stop the old version starting again.
        let _ = child.kill();
        let _ = child.wait();
    }
    // The new version didn't come up: put the old one back.
    let _ = std::fs::rename(exe, exe.with_file_name("pier.failed.exe"));
    let _ = std::fs::rename(&old, exe);
    restart(exe);
    Err("the new version didn't start, so Pier went back to this one".into())
}

fn old_path(exe: &Path) -> PathBuf {
    exe.with_file_name("pier.old.exe")
}

fn restart(exe: &Path) {
    let _ = Command::new(exe).spawn();
}

/// After an update: removes the previous version left beside the exe. Returns true when done.
pub fn cleanup_old() -> bool {
    let Ok(exe) = std::env::current_exe() else { return true };
    let old = old_path(&exe);
    let _ = std::fs::remove_file(exe.with_file_name("pier.failed.exe"));
    !old.exists() || std::fs::remove_file(&old).is_ok()
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real thing, against GitHub: find the latest release, download it, check its signature.
    /// Run after publishing: `cargo test -p pier published_release_verifies -- --ignored`
    #[test]
    #[ignore]
    fn published_release_verifies() {
        let (r, _) = check().expect("latest release");
        let dir = std::env::temp_dir().join("pier-release-check");
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, sig) = (dir.join("pier.exe"), dir.join("pier.exe.minisig"));
        let (exe_url, sig_url) = (r.exe_url.expect("pier.exe asset"), r.sig_url.expect("pier.exe.minisig asset"));
        download(&exe_url, &exe).unwrap();
        download(&sig_url, &sig).unwrap();
        verify(&exe, &sig, &r.version).expect("signature matches the built-in key and names this version");
        // A changed byte must fail.
        let mut bytes = std::fs::read(&exe).unwrap();
        bytes[1000] ^= 1;
        std::fs::write(&exe, bytes).unwrap();
        assert!(verify(&exe, &sig, &r.version).is_err());
        println!("verified {} ({exe_url})", r.version);
    }

    /// A throwaway key pair and a signature over `data` with `comment`, like pier-release makes.
    fn signed(data: &[u8], comment: &str) -> (String, String) {
        let kp = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let sig = minisign::sign(None, &kp.sk, std::io::Cursor::new(data), Some(comment), None).unwrap();
        (kp.pk.to_box().unwrap().to_string(), sig.to_string())
    }

    #[test]
    fn accepts_a_signature_for_this_file_and_version() {
        let (pk, sig) = signed(b"exe", "file:pier.exe version:0.2.0");
        assert_eq!(verify_with(&pk, b"exe", &sig, "0.2.0"), Ok(()));
        assert_eq!(verify_with(&pk, b"exe", &sig, "v0.2.0"), Ok(()));
    }

    #[test]
    fn refuses_changed_files_and_other_keys() {
        let (pk, sig) = signed(b"exe", "file:pier.exe version:0.2.0");
        let (other_pk, _) = signed(b"exe", "file:pier.exe version:0.2.0");
        assert!(verify_with(&pk, b"exf", &sig, "0.2.0").is_err());
        assert!(verify_with(&other_pk, b"exe", &sig, "0.2.0").is_err());
        assert!(verify_with(&pk, b"exe", "<html>404</html>", "0.2.0").is_err());
    }

    #[test]
    fn refuses_a_signature_for_another_version_or_file() {
        // An older signed pier.exe published as a newer release must not install.
        let (pk, sig) = signed(b"exe", "file:pier.exe version:0.1.0");
        assert!(verify_with(&pk, b"exe", &sig, "0.2.0").is_err());
        let (pk, sig) = signed(b"exe", "file:pier.exe version:0.9.0-rc.1");
        assert!(verify_with(&pk, b"exe", &sig, "0.9.0").is_err());
        let (pk, sig) = signed(b"exe", "file:other.exe version:0.2.0");
        assert!(verify_with(&pk, b"exe", &sig, "0.2.0").is_err());
        // Signatures from before versions were signed (0.1.0) name no version.
        let (pk, sig) = signed(b"exe", "file:pier.exe");
        assert!(verify_with(&pk, b"exe", &sig, "0.2.0").is_err());
    }

    #[test]
    fn release_key_is_readable() {
        // Fails if keys/pier.pub is missing or mangled: Pier could then never install an update.
        assert!(can_verify());
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("v0.3.0", "0.2.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("v0.1.5", "0.2.0"));
    }

    #[test]
    fn reads_a_release() {
        let r = parse_release(
            r#"{ "tag_name": "v0.3.0", "body": "Faster.\r\nSmaller.",
                 "assets": [ { "name": "pier.exe", "browser_download_url": "https://x/pier.exe" },
                             { "name": "pier.exe.minisig", "browser_download_url": "https://x/pier.exe.minisig" } ] }"#,
        )
        .unwrap();
        assert_eq!(r.version, "0.3.0");
        assert_eq!(r.notes, "Faster.\nSmaller.");
        assert_eq!(r.exe_url.as_deref(), Some("https://x/pier.exe"));
        assert_eq!(r.sig_url.as_deref(), Some("https://x/pier.exe.minisig"));
    }
}
