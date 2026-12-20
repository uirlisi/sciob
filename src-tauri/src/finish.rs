//! Give finished downloads their names.
//!
//! yt-dlp saves every video as "sciob-<id>" in the download's own temporary
//! folder, so no title can get in its way, and the name can be edited until
//! the very end. Only then do the files move to the folder the user chose.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tauri::{AppHandle, Manager};

use crate::args::FILE_PREFIX;
use crate::library::{self, Group};
use crate::links::Site;
use crate::progress::Info;
use crate::queue::Job;
use crate::{names, AppState};

/// What Sciob remembers a video by, in `downloads.json`. An id is unique only
/// within its site, so other sites get the name yt-dlp has for them in front,
/// just as in its "download archive". "" for a video that can't be told apart:
/// for a plain file on a web page, the id is only the file's name.
fn key(site: Site, info: &Info) -> String {
    match (site, info.extractor.to_lowercase().as_str()) {
        (Site::Other, "" | "generic") => String::new(),
        (Site::Other, extractor) => format!("{extractor} {}", info.id),
        _ => info.id.clone(),
    }
}

/// The key and file in `known` for an id as yt-dlp prints it.
pub fn find_known<'a>(known: &'a HashMap<String, PathBuf>, site: Site, id: &str) -> Option<(&'a String, &'a PathBuf)> {
    if site != Site::Other {
        return known.get_key_value(id);
    }
    known.iter().find(|(key, _)| key.split_once(' ').is_some_and(|(_, known)| known == id))
}

/// What a file's name shares with the other files of its video. An id, and so
/// the name, may contain dots.
fn stem_of<'a>(name: &'a str, items: &HashMap<String, Info>) -> &'a str {
    let starts = |stem: &&String| name.strip_prefix(stem.as_str()).is_some_and(|rest| rest.starts_with('.'));
    match items.keys().filter(starts).map(String::len).max() {
        Some(len) => &name[..len],
        None => name.split('.').next().unwrap_or_default(),
    }
}

/// The finished files of one run of yt-dlp.
pub struct Finisher<'a> {
    pub app: &'a AppHandle,
    pub job: &'a Job,
    /// Where yt-dlp puts finished files.
    pub done: PathBuf,
    /// The same videos already in the target folder: id -> file.
    pub known: HashMap<String, PathBuf>,
    /// By `Info::stem`.
    pub items: HashMap<String, Info>,
    /// Files yt-dlp has reported as finished, not yet moved.
    pub reported: Vec<PathBuf>,
}

/// Every file in a folder and its subfolders.
fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() { walk(&path, files) } else { files.push(path) }
    }
}

fn file_stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

impl Finisher<'_> {
    /// Move finished files into place: those yt-dlp has reported, or
    /// everything once it ended well.
    pub fn publish(&mut self, everything: bool) -> Result<(), String> {
        let reported = std::mem::take(&mut self.reported);
        let mut files = Vec::new();
        walk(&self.done, &mut files);

        // Our own names make one group per video; with "-o" in the extra
        // options, files have the user's names and keep them.
        let mut videos: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        let mut others = Vec::new();
        for file in files {
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let stem = stem_of(&name, &self.items);
            if stem.starts_with(FILE_PREFIX) && file.parent() == Some(&self.done) {
                videos.entry(stem.to_string()).or_default().push(file);
            } else {
                others.push(file);
            }
        }
        for (stem, mut files) in videos {
            let is_main = |f: &PathBuf| reported.contains(f);
            if everything || files.iter().any(is_main) {
                let size = |f: &PathBuf| f.metadata().map_or(0, |m| m.len());
                files.sort_by_key(|f| (!is_main(f), std::cmp::Reverse(size(f))));
                self.place(&stem, &files)?;
            }
        }
        for file in others.into_iter().filter(|f| everything || reported.contains(f)) {
            let inside = file.strip_prefix(&self.done).ok().and_then(Path::parent).unwrap_or(Path::new(""));
            let stem = file_stem(&file);
            let files = [file.clone()];
            let moved = Group { files: &files, stem: &stem }
                .move_to(&Path::new(&self.job.target).join(inside), &stem, None)
                .map_err(|e| self.cant_move(&e))?;
            self.add(moved, reported.contains(&file), None);
        }
        // "-o" or "-P" with a full path: already where the user wants it.
        for file in reported.into_iter().filter(|f| !f.starts_with(&self.done)) {
            self.add((file_stem(&file), vec![file]), true, None);
        }
        Ok(())
    }

    fn cant_move(&self, e: &std::io::Error) -> String {
        format!("the finished file couldn't be moved to {}: {e}", self.job.target)
    }

    /// Move one video, and what belongs to it, under its name.
    fn place(&self, stem: &str, files: &[PathBuf]) -> Result<(), String> {
        let id = &stem[FILE_PREFIX.len()..];
        let item = self.items.get(stem);
        let key = item.map_or(id.to_string(), |i| key(self.job.site, i));
        let title = item.map_or("", |i| &i.title);
        let used = self.app.state::<AppState>().lock().queue.get(self.job.id).map(|j| j.name.clone()).unwrap_or_default();
        let mut name = match item {
            Some(Info { index: Some(index), count: Some(count), .. }) if *count > 1 => {
                let part = if self.job.site == Site::X { names::part_of_post(title, *index, &used) } else { None };
                part.unwrap_or_else(|| names::numbered(*index, *count, &names::suggest(title)))
            }
            _ if !used.is_empty() => used.clone(),
            _ => names::suggest(title),
        };
        if name.is_empty() {
            name = id.to_string();
        }
        let dir = Path::new(&self.job.target);
        let group = Group { files, stem };
        let replace = if self.job.options.overwrite { self.known.get(&key).map(PathBuf::as_path) } else { None };
        let moved = group
            .move_to(dir, &names::fit(&name, dir, group.longest_suffix()), replace)
            .map_err(|e| self.cant_move(&e))?;

        let state = self.app.state::<AppState>();
        if !key.is_empty() {
            state.lock().library.record(self.job.site, &key, &moved.1[0], None);
        }
        self.add(moved, true, Some((&key, &used)));
        Ok(())
    }

    /// Put moved files on the download's row. `video` is the video's key and
    /// the name the row had when the files were moved.
    fn add(&self, (stem, mut paths): (String, Vec<PathBuf>), is_video: bool, video: Option<(&str, &str)>) {
        let state = self.app.state::<AppState>();
        let mut inner = state.lock();
        let Some(job) = inner.queue.get(self.job.id) else { return };
        if is_video {
            job.files.push(paths.remove(0).to_string_lossy().into_owned());
            if let Some((key, used)) = video {
                job.already_there = false;
                job.video_key = key.to_string();
                // Unless it was edited during the move: then it's renamed again.
                if job.name == used {
                    job.name = stem.clone();
                }
            } else {
                job.name = stem.clone();
            }
            job.stem = stem;
        }
        job.extras.extend(paths);
    }
}

/// One rename at a time, so that the last name typed wins.
static RENAMING: Mutex<()> = Mutex::new(());

/// Make the files of a finished download match the name on its row.
pub fn rename(app: &AppHandle, id: u64) -> Result<(), String> {
    let _one = RENAMING.lock().unwrap_or_else(|p| p.into_inner());
    let state = app.state::<AppState>();
    let Some(job) = state.lock().queue.get(id).cloned() else { return Ok(()) };
    if job.playlist || job.files.len() != 1 || job.name == job.stem {
        return Ok(());
    }
    let mut files = vec![PathBuf::from(&job.files[0])];
    // Only files named after the video follow it.
    files.extend(job.extras.iter().filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&job.stem))).cloned());
    let group = Group { files: &files, stem: &job.stem };
    let dir = files[0].parent().unwrap_or(Path::new("")).to_path_buf();
    let result = if files[0].is_file() {
        group
            .move_to(&dir, &names::fit(&job.name, &dir, group.longest_suffix()), None)
            .map_err(|e| format!("The file couldn't be renamed. If it's open in a player, close it and try again.\n\n{e}"))
    } else {
        Err(format!("The file is no longer there:\n{}", job.files[0]))
    };

    let mut inner = state.lock();
    if let Ok((_, paths)) = &result {
        if !job.video_key.is_empty() {
            inner.library.record(job.site, &job.video_key, &paths[0], Some(&files[0]));
        }
    }
    let Some(row) = inner.queue.get(id) else { return Ok(()) };
    match result {
        Ok((stem, mut paths)) => {
            row.files = vec![paths.remove(0).to_string_lossy().into_owned()];
            row.extras = paths;
            if row.name == job.name {
                row.name = stem.clone();
            }
            row.stem = stem;
            Ok(())
        }
        Err(e) => {
            row.name = row.stem.clone();
            Err(e)
        }
    }
}

/// The videos of this job's site that are in its folder already, by `key`.
pub fn known(app: &AppHandle, job: &Job) -> HashMap<String, PathBuf> {
    let dir = Path::new(&job.target);
    let entries = app.state::<AppState>().lock().library.entries_in(job.site, dir);
    library::already_in(&entries, dir, &job.options.format) // formats are named by extension
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(extractor: &str, id: &str) -> Info {
        Info { id: id.into(), extractor: extractor.into(), ..Default::default() }
    }

    #[test]
    fn videos_of_other_sites_are_told_apart() {
        assert_eq!(key(Site::YouTube, &info("Youtube", "a")), "a");
        assert_eq!(key(Site::Other, &info("Vimeo", "1")), "vimeo 1");
        assert_eq!(key(Site::Other, &info("Generic", "index")), "", "many pages have an index");

        let known = HashMap::from([("vimeo 1".to_string(), PathBuf::from("V.mp4")), ("2".into(), PathBuf::from("Y.mp4"))]);
        let file = |site, id| find_known(&known, site, id).map(|(_, path)| path.to_str().unwrap());
        assert_eq!((file(Site::Other, "1"), file(Site::YouTube, "2")), (Some("V.mp4"), Some("Y.mp4")));
        assert_eq!((file(Site::Other, "2"), file(Site::YouTube, "1")), (None, None));
    }

    #[test]
    fn dots_in_an_id() {
        let items = HashMap::from(["sciob-a", "sciob-a.b"].map(|s| (s.to_string(), info("", ""))));
        assert_eq!(stem_of("sciob-a.b.mp4", &items), "sciob-a.b");
        assert_eq!(stem_of("sciob-a.en.srt", &items), "sciob-a");
        assert_eq!(stem_of("sciob-c.en.srt", &items), "sciob-c");
    }
}
