//! Settings, in `settings.json` in the app's data folder.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::links::Site;

/// Set to a folder to keep a test run away from the real settings.
pub const DATA_DIR_ENV: &str = "SCIOB_DATA_DIR";

pub const MAX_RECENT: usize = 10;

/// The folder from `SCIOB_DATA_DIR`, if this is a test run.
pub fn test_data_dir() -> Option<PathBuf> {
    std::env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The download options, as ticked in the window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    /// "mp4", "mkv", "mp3" or "m4a".
    pub format: String,
    /// Largest picture height, e.g. 1080. 0 = no limit.
    pub max_height: u32,
    pub subtitles: bool,
    /// Language codes separated by commas: "en, ga".
    pub sub_langs: String,
    pub auto_subs: bool,
    pub embed_thumbnail: bool,
    pub embed_metadata: bool,
    pub embed_chapters: bool,
    pub playlist: bool,
    pub remove_sponsors: bool,
    pub use_cookies: bool,
    pub overwrite: bool,
    /// Hold each download until its file name is confirmed.
    pub check_names: bool,
    /// Extra yt-dlp options, typed as on a command line.
    pub extra: String,
    /// Also take links to sites Sciob doesn't know. The switch is in Setup.
    pub other_sites: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            format: "mp4".into(),
            max_height: 1080,
            subtitles: false,
            sub_langs: "en".into(),
            auto_subs: false,
            embed_thumbnail: false,
            embed_metadata: true,
            embed_chapters: true,
            playlist: false,
            remove_sponsors: false,
            // Off: most videos don't need it, and using an account for
            // downloads carries a small risk for that account.
            use_cookies: false,
            overwrite: false,
            check_names: false,
            extra: String::new(),
            other_sites: false,
        }
    }
}

/// Everything the app remembers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub options: Options,
    /// Where downloads go ("" = the Downloads folder).
    pub target: String,
    pub favorites: Vec<String>,
    /// Newest first.
    pub recents: Vec<String>,
    /// Paths of the user's cookies files ("" = none). Never their contents.
    pub youtube_cookies: String,
    pub facebook_cookies: String,
    pub x_cookies: String,
    /// "light" / "dark" once picked; "" = follow Windows.
    pub theme: String,
}

/// Windows paths compare without regard to case or a trailing backslash.
fn same_path(a: &str, b: &str) -> bool {
    let norm = |p: &str| p.trim_end_matches(['\\', '/']).to_lowercase();
    norm(a) == norm(b)
}

impl Settings {
    pub fn cookies_path(&self, site: Site) -> &str {
        match site {
            Site::YouTube => &self.youtube_cookies,
            Site::Facebook => &self.facebook_cookies,
            Site::X => &self.x_cookies,
            Site::Rumble | Site::BitChute | Site::Odysee | Site::Other => "",
        }
    }

    pub fn set_cookies_path(&mut self, site: Site, path: String) {
        match site {
            Site::YouTube => self.youtube_cookies = path,
            Site::Facebook => self.facebook_cookies = path,
            Site::X => self.x_cookies = path,
            Site::Rumble | Site::BitChute | Site::Odysee | Site::Other => {}
        }
    }

    /// Put a folder at the top of the recent list.
    pub fn add_recent(&mut self, path: &str) {
        self.recents.retain(|p| !same_path(p, path));
        self.recents.insert(0, path.to_string());
        self.recents.truncate(MAX_RECENT);
    }

    pub fn is_favorite(&self, path: &str) -> bool {
        self.favorites.iter().any(|p| same_path(p, path))
    }

    pub fn toggle_favorite(&mut self, path: &str) {
        if self.is_favorite(path) {
            self.favorites.retain(|p| !same_path(p, path));
        } else {
            self.favorites.push(path.to_string());
        }
    }

    /// Drop a folder from both lists (the folder itself is untouched).
    pub fn forget(&mut self, path: &str) {
        self.favorites.retain(|p| !same_path(p, path));
        self.recents.retain(|p| !same_path(p, path));
    }

    pub fn knows(&self, path: &str) -> bool {
        self.is_favorite(path) || self.recents.iter().any(|p| same_path(p, path))
    }
}

/// Copy values from `from` over those in `into`, key by key, but only where
/// the type matches. A damaged value then costs one setting, not all of them.
fn merge(into: &mut Map<String, Value>, from: &Map<String, Value>) {
    for (key, slot) in into.iter_mut() {
        let Some(new) = from.get(key) else { continue };
        match (slot, new) {
            (Value::Object(a), Value::Object(b)) => merge(a, b),
            (slot @ Value::Array(_), Value::Array(items)) => {
                *slot = items.iter().filter(|i| i.is_string()).cloned().collect();
            }
            (slot, new) => {
                let fits = match slot {
                    Value::String(_) => new.is_string(),
                    Value::Bool(_) => new.is_boolean(),
                    Value::Number(_) => new.as_u64().is_some_and(|n| n <= u32::MAX as u64),
                    _ => false,
                };
                if fits {
                    *slot = new.clone();
                }
            }
        }
    }
}

fn to_map<T: Serialize>(value: &T) -> Map<String, Value> {
    match serde_json::to_value(value) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

impl Options {
    /// The options with some keys changed (as sent by the page).
    pub fn patched(&self, patch: &Map<String, Value>) -> Options {
        let mut data = to_map(self);
        merge(&mut data, patch);
        let mut new: Options = serde_json::from_value(Value::Object(data)).unwrap_or_else(|_| self.clone());
        if !["mp4", "mkv", "mp3", "m4a"].contains(&new.format.as_str()) {
            new.format = self.format.clone();
        }
        new
    }
}

/// Load the settings; a missing or unreadable file gives the defaults.
pub fn load(path: &Path) -> Settings {
    let mut data = to_map(&Settings::default());
    if let Some(Value::Object(saved)) = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()) {
        merge(&mut data, &saved);
    }
    serde_json::from_value(Value::Object(data)).unwrap_or_default()
}

pub fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Write a temporary file first and rename it over the real one, so a
    // crash mid-write can't leave a half-written settings file.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(settings)?)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trip_and_damaged_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("settings.json");
        assert_eq!(load(&path), Settings::default());

        let mut s = Settings { target: r"D:\Físeáin".into(), ..Default::default() };
        s.options.format = "mp3".into();
        s.add_recent(r"D:\a");
        save(&path, &s).unwrap();
        assert_eq!(load(&path), s);

        let damaged = json!({
            "target": 5,
            "favorites": [r"D:\x", 3],
            "options": {"format": "mkv", "maxHeight": "big", "subtitles": true}
        });
        std::fs::write(&path, damaged.to_string()).unwrap();
        let s = load(&path);
        assert_eq!(s.target, "");
        assert_eq!(s.favorites, [r"D:\x"]);
        assert_eq!((s.options.format.as_str(), s.options.max_height, s.options.subtitles), ("mkv", 1080, true));

        std::fs::write(&path, "{ broken").unwrap();
        assert_eq!(load(&path), Settings::default());
    }

    #[test]
    fn recents_and_favorites() {
        let mut s = Settings::default();
        for i in 0..12 {
            s.add_recent(&format!(r"D:\{i}"));
        }
        assert_eq!(s.recents.len(), MAX_RECENT);
        s.add_recent(r"d:\5\");
        assert_eq!(s.recents[0], r"d:\5\");
        assert_eq!(s.recents.len(), MAX_RECENT, "same folder in another spelling isn't added twice");
        s.toggle_favorite(r"D:\Fav");
        assert!(s.is_favorite(r"d:\fav\"));
        s.add_recent(r"D:\Fav");
        s.forget(r"D:\fav");
        assert!(!s.knows(r"D:\Fav"));
    }

    #[test]
    fn patch_ignores_unknown_and_invalid() {
        let o = Options::default();
        let patch = json!({"format": "exe", "maxHeight": 720, "nope": 1, "overwrite": "yes"});
        let new = o.patched(patch.as_object().unwrap());
        assert_eq!((new.format.as_str(), new.max_height, new.overwrite), ("mp4", 720, false));
    }
}
