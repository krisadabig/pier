use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    pub button: Button,
    /// Hide the button while a full-screen app (game, video) is in front.
    pub hide_on_fullscreen: bool,
    /// Show a small dot under apps that are open.
    pub running_dots: bool,
    pub downloads: Downloads,
    /// Look for a new version of Pier once a day.
    pub check_updates: bool,
    /// The pie menu, in order. Missing = build one (first run, or a config from the dock version).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub menu: Option<Vec<MenuItem>>,
    /// Gesture settings (planned for a later version).
    #[serde(skip_serializing_if = "serde_json::Map::is_empty")]
    pub gestures: serde_json::Map<String, serde_json::Value>,
    /// Pinned apps from the dock version of Pier. Read once to build the menu, never written.
    #[serde(skip_serializing)]
    pub pinned: Option<Vec<Pinned>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Button {
    /// Diameter in logical pixels (at 100 % display scaling).
    pub size: u32,
    /// Opacity when not in use, 0.1 to 1.0.
    pub idle_opacity: f32,
    /// Seconds before the button fades.
    pub fade_after: f32,
    /// Milliseconds to hold the button before the pie opens (moving sooner drags it).
    pub hold_ms: u32,
}

impl Default for Button {
    fn default() -> Self {
        Self { size: 48, idle_opacity: 0.4, fade_after: 3.0, hold_ms: 250 }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Downloads {
    /// Folder to show. Empty = your Downloads folder.
    pub path: Option<String>,
    /// Custom icon (.ico or .png).
    pub icon: Option<String>,
    /// How many of the newest files the fan shows (up to 12).
    pub items: usize,
}

impl Default for Downloads {
    fn default() -> Self {
        Self { path: None, icon: None, items: 10 }
    }
}

/// One slice of the pie.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MenuItem {
    #[serde(flatten)]
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Custom icon (.ico or .png).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    /// Open an app, file, folder or link. If the app is already open, switch to it.
    Open {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        args: Option<String>,
    },
    Start,
    Downloads,
    RecycleBin,
    Submenu {
        #[serde(default)]
        items: Vec<MenuItem>,
    },
}

impl MenuItem {
    pub fn new(action: Action) -> Self {
        Self { action, name: None, icon: None }
    }
}

/// A pinned app in the dock version's config.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Pinned {
    pub path: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub args: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            button: Button::default(),
            hide_on_fullscreen: true,
            running_dots: true,
            downloads: Downloads::default(),
            check_updates: true,
            menu: None,
            gestures: serde_json::Map::new(),
            pinned: None,
        }
    }
}

impl Config {
    pub fn menu(&self) -> &[MenuItem] {
        self.menu.as_deref().unwrap_or(&[])
    }
}

/// Where settings live: `data\` beside pier.exe (Pier is portable), or `%APPDATA%\Pier` when
/// that folder can't be written to (Program Files, a read-only drive). Decided once per run.
pub fn config_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("data")));
        let dir = choose_dir(beside.as_deref(), appdata_dir(), writable);
        copy_old_settings(&dir);
        dir
    })
    .clone()
}

/// Where Pier 0.1 kept its settings; now only the fallback.
pub fn appdata_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("Pier")
}

fn choose_dir(beside: Option<&Path>, appdata: PathBuf, writable: impl Fn(&Path) -> bool) -> PathBuf {
    match beside {
        Some(b) if writable(b) => b.to_path_buf(),
        _ => appdata,
    }
}

/// Creates `dir` and checks a file can be written there.
fn writable(dir: &Path) -> bool {
    let probe = dir.join(".write-test");
    let ok = std::fs::create_dir_all(dir).is_ok() && std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

/// First run of the portable version: bring the settings over from %APPDATA%\Pier. The old
/// copy stays (several Pier folders may each take it); "Remove Pier from this PC" deletes it.
fn copy_old_settings(dir: &Path) {
    copy_from(&appdata_dir(), dir);
}

/// No logging here: the log lives in the folder being decided.
fn copy_from(old: &Path, dir: &Path) {
    if dir == old || dir.join("config.json").exists() || !old.join("config.json").exists() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(old) else { return };
    for e in rd.flatten().filter(|e| e.path().is_file()) {
        let _ = std::fs::copy(e.path(), dir.join(e.file_name()));
    }
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn modified_time() -> Option<std::time::SystemTime> {
    std::fs::metadata(config_path()).and_then(|m| m.modified()).ok()
}

fn tidy(c: &mut Config) {
    c.button.size = c.button.size.clamp(24, 128);
    c.button.idle_opacity = c.button.idle_opacity.clamp(0.1, 1.0);
    c.button.fade_after = c.button.fade_after.clamp(1.0, 60.0);
    c.button.hold_ms = c.button.hold_ms.clamp(120, 1000);
    c.downloads.items = c.downloads.items.clamp(1, 12);
}

pub fn parse(text: &str) -> Result<Config, String> {
    // Notepad and PowerShell can start the file with an invisible byte-order mark.
    let text = text.trim_start_matches('\u{feff}');
    let mut c: Config = serde_json::from_str(text).map_err(|e| e.to_string())?;
    tidy(&mut c);
    Ok(c)
}

/// The menu for a first run, or for a config from the dock version of Pier.
pub fn default_menu(pins: Vec<Pinned>) -> Vec<MenuItem> {
    let mut m = vec![MenuItem::new(Action::Start), MenuItem::new(Action::Downloads), MenuItem::new(Action::RecycleBin)];
    m.extend(pins.into_iter().map(|p| MenuItem {
        action: Action::Open { path: p.path, args: p.args },
        name: p.name,
        icon: p.icon,
    }));
    m
}

/// Loads the config. Returns an error message if the file is broken (with defaults in its place).
/// A first run, or a config from the dock version, gets a menu built and saved.
pub fn load() -> (Config, Option<String>) {
    let path = config_path();
    let (mut c, migrate) = match std::fs::read_to_string(&path) {
        Ok(text) => match parse(&text) {
            Ok(c) => {
                let m = c.menu.is_none();
                if !m {
                    // The last settings that worked, for the settings window's "Use last good settings".
                    let good = last_good_path();
                    if std::fs::read_to_string(&good).ok().as_deref() != Some(text.as_str()) {
                        let _ = write_atomic(&good, &text);
                    }
                }
                if m {
                    // Keep the dock version's file in case something is missing after the move.
                    let _ = std::fs::write(config_dir().join("config.dock-backup.json"), &text);
                }
                (c, m)
            }
            Err(e) => {
                let mut c = Config::default();
                c.menu = Some(default_menu(Vec::new()));
                return (c, Some(format!("{}\n\n{}", path.display(), e)));
            }
        },
        Err(_) => (Config::default(), true),
    };
    if migrate {
        let pins = c.pinned.take().unwrap_or_else(taskbar_pins);
        c.menu = Some(default_menu(pins));
        let _ = save(&c);
    }
    (c, None)
}

pub fn save(c: &Config) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(c).map_err(std::io::Error::other)?;
    write_atomic(&config_path(), &text)
}

/// Fresh settings: the default menu with the apps pinned to the taskbar.
pub fn defaults() -> Config {
    Config { menu: Some(default_menu(taskbar_pins())), ..Config::default() }
}

pub fn last_good_path() -> PathBuf {
    config_dir().join("config.last-good.json")
}

/// Writes to a temporary file, then renames it over `path`, so a reader never sees half a file.
pub fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Shortcuts pinned to the Windows taskbar, to start with something familiar.
fn taskbar_pins() -> Vec<Pinned> {
    let Some(appdata) = std::env::var_os("APPDATA") else { return Vec::new() };
    let dir = PathBuf::from(appdata).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .collect();
    v.sort();
    // The menu already has its own Downloads item, so a pinned Downloads folder would show twice.
    let downloads = crate::system::downloads_folder();
    v.into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|p| !same_folder(&crate::icons::resolve_target(p), &downloads))
        .map(|path| Pinned { path, ..Default::default() })
        .collect()
}

/// Whether two folder paths are the same folder, ignoring case and a trailing backslash.
fn same_folder(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    !a.is_empty() && norm(a) == norm(b)
}

// ----- where the button sits (kept apart from config.json so dragging never rewrites it) -----

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Left,
    Right,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct State {
    pub edge: Edge,
    /// Height of the button's centre, 0.0 (top) to 1.0 (bottom) of the work area.
    pub y: f32,
    pub hint_shown: bool,
    /// When Pier last looked for an update (seconds since 1970).
    pub update_checked: u64,
    /// A newer version found by that check, such as "0.3.0".
    pub update_available: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self { edge: Edge::Right, y: 0.5, hint_shown: false, update_checked: 0, update_available: None }
    }
}

fn state_path() -> PathBuf {
    config_dir().join("state.json")
}

pub fn load_state() -> State {
    std::fs::read_to_string(state_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_state(s: &State) {
    if let Ok(t) = serde_json::to_string_pretty(s) {
        let _ = write_atomic(&state_path(), &t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_live_beside_the_exe_unless_read_only() {
        let beside = Path::new(r"C:\Tools\Pier\data");
        let appdata = PathBuf::from(r"C:\Users\u\AppData\Roaming\Pier");
        assert_eq!(choose_dir(Some(beside), appdata.clone(), |_| true), beside);
        assert_eq!(choose_dir(Some(beside), appdata.clone(), |_| false), appdata);
        assert_eq!(choose_dir(None, appdata.clone(), |_| true), appdata);
    }

    #[test]
    fn recognises_the_downloads_folder() {
        let dl = r"C:\Users\u\Downloads";
        assert!(same_folder(r"C:\Users\u\Downloads", dl));
        assert!(same_folder(r"c:\users\U\downloads\", dl));
        assert!(same_folder("C:/Users/u/Downloads", dl));
        assert!(!same_folder(r"C:\Users\u\Downloads\old", dl));
        assert!(!same_folder(r"C:\Users\u\Documents", dl));
        assert!(!same_folder("", ""), "an unreadable shortcut is never treated as Downloads");
    }

    #[test]
    fn copies_old_settings_once() {
        let root = std::env::temp_dir().join(format!("pier-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root); // left over from an earlier run that failed
        let (old, new) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("config.json"), "{}").unwrap();
        std::fs::write(old.join("state.json"), "{}").unwrap();
        copy_from(&old, &new);
        assert!(new.join("config.json").exists() && new.join("state.json").exists());
        std::fs::write(new.join("config.json"), "mine").unwrap();
        copy_from(&old, &new);
        assert_eq!(std::fs::read_to_string(new.join("config.json")).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reads_menu_items() {
        let c = parse(
            r#"{ "menu": [
                { "action": "start" },
                { "action": "open", "path": "C:\\a.exe", "name": "A", "args": "-x" },
                { "action": "submenu", "name": "More", "items": [ { "action": "recycle_bin" } ] }
            ] }"#,
        )
        .unwrap();
        let m = c.menu();
        assert_eq!(m[0].action, Action::Start);
        assert_eq!(m[1].action, Action::Open { path: "C:\\a.exe".into(), args: Some("-x".into()) });
        assert_eq!(m[1].name.as_deref(), Some("A"));
        match &m[2].action {
            Action::Submenu { items } => assert_eq!(items[0].action, Action::RecycleBin),
            _ => panic!("not a submenu"),
        }
    }

    #[test]
    fn dock_config_has_no_menu_but_keeps_pins() {
        let c = parse(r#"{ "icon_size": 48, "pinned": [ { "path": "C:\\b.lnk" } ], "file_manager": "C:\\arke.exe" }"#)
            .unwrap();
        assert!(c.menu.is_none());
        assert_eq!(c.pinned.as_ref().unwrap()[0].path, "C:\\b.lnk");
        let m = default_menu(c.pinned.clone().unwrap());
        assert_eq!(m.len(), 4);
        // Settings Pier no longer has (like the old file_manager) are ignored, not errors.
    }

    #[test]
    fn keeps_fade_time_in_the_sliders_range() {
        // The Fade after slider goes 1–60 s; a value outside that would jump when first dragged.
        let fade = |v: &str| parse(&format!(r#"{{ "button": {{ "fade_after": {v} }} }}"#)).unwrap().button.fade_after;
        assert_eq!(fade("600"), 60.0);
        assert_eq!(fade("0.2"), 1.0);
        assert_eq!(fade("12"), 12.0);
    }

    #[test]
    fn accepts_a_byte_order_mark() {
        let c = parse("\u{feff}{ \"menu\": [ { \"action\": \"start\" } ] }").unwrap();
        assert_eq!(c.menu()[0].action, Action::Start);
    }

    #[test]
    fn writes_back_what_it_reads() {
        let mut c = Config::default();
        c.menu = Some(default_menu(vec![Pinned { path: "C:\\x.exe".into(), ..Default::default() }]));
        let text = serde_json::to_string(&c).unwrap();
        assert!(!text.contains("pinned"));
        assert_eq!(parse(&text).unwrap().menu, c.menu);
    }
}
