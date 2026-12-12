//! Installed apps, as listed in the Start menu (its shortcuts).

use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct App {
    pub name: String,
    pub path: String,
}

/// Every Start menu shortcut (yours and everyone's), by name, without uninstallers or duplicates.
pub fn list() -> Vec<App> {
    let mut roots = Vec::new();
    if let Some(a) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Some(p) = std::env::var_os("ProgramData") {
        roots.push(PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    let mut out = Vec::new();
    for r in roots {
        walk(&r, 0, &mut out);
    }
    tidy(out)
}

fn walk(dir: &Path, depth: u32, out: &mut Vec<App>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 4 {
                walk(&p, depth + 1, out);
            }
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
            let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            out.push(App { name, path: p.to_string_lossy().into_owned() });
        }
    }
}

fn tidy(mut v: Vec<App>) -> Vec<App> {
    v.retain(|a| {
        let n = a.name.to_lowercase();
        !n.contains("uninstall") && !n.is_empty()
    });
    v.sort_by_key(|a| a.name.to_lowercase());
    v.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    v
}

/// Apps whose name contains every word of `query` (any case).
pub fn filter<'a>(apps: &'a [App], query: &str) -> Vec<&'a App> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    apps.iter().filter(|a| {
        let n = a.name.to_lowercase();
        words.iter().all(|w| n.contains(w.as_str()))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(n: &str) -> App {
        App { name: n.into(), path: format!(r"C:\{n}.lnk") }
    }

    #[test]
    fn sorts_drops_uninstallers_and_duplicates() {
        let v = tidy(vec![app("zed"), app("Brave"), app("Uninstall Brave"), app("brave")]);
        let names: Vec<&str> = v.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Brave", "zed"]);
    }

    #[test]
    fn matches_every_word() {
        let v = vec![app("Visual Studio Code"), app("Steam")];
        assert_eq!(filter(&v, "code vis").len(), 1);
        assert_eq!(filter(&v, "").len(), 2);
        assert!(filter(&v, "xyz").is_empty());
    }
}
