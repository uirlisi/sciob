//! Remember which file holds which video, and move files into place.
//!
//! File names no longer contain the video's id, so `downloads.json` is how
//! Sciob knows that a video is already in a folder.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::links::Site;

/// Older entries are forgotten.
const MAX_ENTRIES: usize = 5000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    site: Site,
    id: String,
    path: String,
}

#[derive(Default)]
pub struct Library {
    file: PathBuf,
    entries: Vec<Entry>,
}

fn lower(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// Windows names compare without regard to case.
fn same(a: &Path, b: &Path) -> bool {
    lower(a) == lower(b)
}

impl Library {
    /// A missing or unreadable file gives an empty list.
    pub fn load(file: PathBuf) -> Library {
        let entries = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Library { file, entries }
    }

    /// Note where a video is. `old` is where it was before a rename.
    pub fn record(&mut self, site: Site, id: &str, path: &Path, old: Option<&Path>) {
        self.entries.retain(|e| {
            let p = Path::new(&e.path);
            !same(p, path) && !old.is_some_and(|o| same(p, o))
        });
        self.entries.push(Entry { site, id: id.into(), path: path.to_string_lossy().into_owned() });
        let extra = self.entries.len().saturating_sub(MAX_ENTRIES);
        self.entries.drain(..extra);
        // Failing to save costs at most a repeated download.
        let tmp = self.file.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string(&self.entries) {
            let _ = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &self.file));
        }
    }

    /// The site's entries for files directly in `dir`.
    pub fn entries_in(&self, site: Site, dir: &Path) -> Vec<Entry> {
        let here = |e: &&Entry| e.site == site && Path::new(&e.path).parent().is_some_and(|p| same(p, dir));
        self.entries.iter().filter(here).cloned().collect()
    }
}

/// "Title [id].mp4", as Sciob 1.0 and the yt.py script named files.
static OLD_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" \[([A-Za-z0-9_-]+)\]\.\w+$").expect("a fixed pattern"));

/// The videos whose files are in `dir` now, with this extension: id -> file.
pub fn already_in(entries: &[Entry], dir: &Path, extension: &str) -> HashMap<String, PathBuf> {
    let files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|found| found.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    let right = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension));
    let mut known = HashMap::new();
    for path in files.iter().filter(|p| right(p)) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if let Some(c) = OLD_NAME.captures(&name) {
            known.insert(c[1].to_string(), path.clone());
        }
    }
    let present: HashSet<String> = files.iter().map(|p| lower(p)).collect();
    for e in entries {
        let path = PathBuf::from(&e.path);
        if right(&path) && present.contains(&lower(&path)) {
            known.insert(e.id.clone(), path);
        }
    }
    known
}

fn rename_patiently(from: &Path, to: &Path) -> std::io::Result<()> {
    // Antivirus software may hold a new file for a moment.
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(_) if tries < 20 && from.exists() => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

/// Files of one video that share the start of their name.
pub struct Group<'a> {
    /// The video itself first, then subtitles and the like.
    pub files: &'a [PathBuf],
    /// What their names start with now.
    pub stem: &'a str,
}

impl Group<'_> {
    /// ".mp4", ".en.srt"
    fn suffix(&self, file: &Path) -> String {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        name.strip_prefix(self.stem).map(str::to_string).unwrap_or(name)
    }

    pub fn longest_suffix(&self) -> usize {
        self.files.iter().map(|f| self.suffix(f).encode_utf16().count()).max().unwrap_or(0)
    }

    /// Move the files to `dir` under a new name, with " (2)" and so on if it's
    /// taken. Only `replace` may be overwritten. Returns the name used and
    /// the new paths.
    pub fn move_to(&self, dir: &Path, name: &str, replace: Option<&Path>) -> std::io::Result<(String, Vec<PathBuf>)> {
        let at = |stem: &str| -> Vec<PathBuf> {
            self.files.iter().map(|f| dir.join(format!("{stem}{}", self.suffix(f)))).collect()
        };
        let free = |p: &PathBuf| {
            !p.exists() || replace.is_some_and(|r| same(p, r)) || self.files.iter().any(|own| same(p, own))
        };
        let mut stem = name.to_string();
        let mut n = 2;
        while !at(&stem).iter().all(free) {
            stem = format!("{name} ({n})");
            n += 1;
        }
        std::fs::create_dir_all(dir)?;
        let mut paths = Vec::new();
        for (i, (from, to)) in self.files.iter().zip(at(&stem)).enumerate() {
            match if from == &to { Ok(()) } else { rename_patiently(from, &to) } {
                Ok(()) => paths.push(to),
                Err(e) if i == 0 => return Err(e),
                Err(_) => paths.push(from.clone()), // the video counts; the rest can stay
            }
        }
        Ok((stem, paths))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path, text: &str) -> PathBuf {
        std::fs::write(path, text).unwrap();
        path.to_path_buf()
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let files = [touch(&from.path().join("sciob-a.mp4"), "new"), touch(&from.path().join("sciob-a.en.srt"), "subs")];
        // Only the subtitles' name is taken, but the two belong together.
        touch(&to.path().join("zoo.en.srt"), "other");
        let group = Group { files: &files, stem: "sciob-a" };
        assert_eq!(group.longest_suffix(), 7);
        let (stem, paths) = group.move_to(to.path(), "Zoo", None).unwrap();
        assert_eq!(stem, "Zoo (2)");
        assert_eq!(paths, [to.path().join("Zoo (2).mp4"), to.path().join("Zoo (2).en.srt")]);
        assert_eq!((read(&paths[0]), read(&to.path().join("zoo.en.srt"))), ("new".into(), "other".into()));

        // Changing only the case isn't a clash with itself.
        let (stem, again) = Group { files: &paths, stem: "Zoo (2)" }.move_to(to.path(), "ZOO (2)", None).unwrap();
        assert_eq!(stem, "ZOO (2)");
        assert_eq!(read(&again[0]), "new");
    }

    #[test]
    fn only_the_same_video_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let old = touch(&dir.path().join("Zoo.mp4"), "old");
        std::fs::create_dir(dir.path().join("t")).unwrap();
        let new = || [touch(&dir.path().join("t").join("sciob-a.mp4"), "new")];
        let (stem, _) = Group { files: &new(), stem: "sciob-a" }.move_to(dir.path(), "Zoo", None).unwrap();
        assert_eq!((stem.as_str(), read(&old).as_str()), ("Zoo (2)", "old"));
        let (stem, _) = Group { files: &new(), stem: "sciob-a" }.move_to(dir.path(), "Zoo", Some(&old)).unwrap();
        assert_eq!((stem.as_str(), read(&old).as_str()), ("Zoo", "new"));
    }

    #[test]
    fn knows_what_is_in_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data").join("downloads.json");
        std::fs::create_dir(dir.path().join("data")).unwrap();
        let mut lib = Library::load(file.clone());
        let zoo = touch(&dir.path().join("Zoo.mp4"), "");
        touch(&dir.path().join("Old one [abc-_123456].mp4"), "");
        lib.record(Site::YouTube, "gone", &dir.path().join("Gone.mp4"), None);
        lib.record(Site::YouTube, "zoo", &dir.path().join("Before.mp4"), None);
        lib.record(Site::YouTube, "zoo", &zoo, Some(&dir.path().join("Before.mp4")));
        lib.record(Site::Facebook, "1", &dir.path().join("sub").join("F.mp4"), None);

        let lib = Library::load(file);
        let entries = lib.entries_in(Site::YouTube, dir.path());
        assert_eq!(entries.len(), 2);
        let known = already_in(&entries, dir.path(), "mp4");
        assert_eq!(known.len(), 2, "{known:?}");
        assert_eq!(known["zoo"], zoo);
        assert!(known.contains_key("abc-_123456"));
        assert!(already_in(&entries, dir.path(), "mp3").is_empty(), "the sound alone is something else");
        assert!(lib.entries_in(Site::Facebook, dir.path()).is_empty());
    }
}
