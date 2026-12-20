//! The list of downloads and the rules for what runs next. One runs at a
//! time. Nothing here touches the disk or starts a process.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::Serialize;

use crate::diagnose::Diagnosis;
use crate::links::{self, Link, Site};
use crate::names;
use crate::progress::{self, Info, Line};
use crate::settings::Options;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

/// One row of the list, as sent to the page.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: u64,
    pub url: String,
    pub site: Site,
    /// The site's name, or its address if Sciob doesn't know it.
    pub source: String,
    pub target: String,
    pub status: Status,
    /// The video's own title; "" until known.
    pub title: String,
    /// The file name to use, without extension; "" until the title is known.
    pub name: String,
    /// More than one video: names are made automatically, with numbers.
    pub playlist: bool,
    /// Waiting for the user to confirm the name.
    pub hold: bool,
    /// The title was looked up, found or not.
    pub title_tried: bool,
    /// "Downloading video", "Converting audio"…
    pub phase: String,
    pub percent: Option<f64>,
    pub speed: Option<f64>,
    pub eta: Option<f64>,
    /// Position in a playlist: 3 of 12.
    pub index: Option<u64>,
    pub count: Option<u64>,
    /// How much of the download is done, 0 to 1. Unlike `percent`, which
    /// starts again for the sound, it only grows.
    #[serde(skip)]
    pub done: f64,
    /// The picture has been downloaded; its sound is next.
    #[serde(skip)]
    picture_done: bool,
    /// Ended in an earlier round: no longer counted in "2 of 5".
    #[serde(skip)]
    past: bool,
    /// Finished files.
    pub files: Vec<String>,
    /// Something worth knowing about a finished download.
    pub note: String,
    pub diagnosis: Option<Diagnosis>,
    /// yt-dlp found its file already there (only with "-o" in the extra
    /// options; otherwise see `skipped`).
    #[serde(skip)]
    pub already_there: bool,
    /// Videos not downloaded because they're in the folder, and the last one.
    #[serde(skip)]
    pub skipped: usize,
    #[serde(skip)]
    pub skipped_id: String,
    #[serde(skip)]
    pub subtitles_refused: bool,
    /// The link leads to more videos than the one downloaded.
    #[serde(skip)]
    only_first: bool,
    /// What the finished file is called now, without extension.
    #[serde(skip)]
    pub stem: String,
    /// See finish::key.
    #[serde(skip)]
    pub video_key: String,
    /// Files that came with the video, such as separate subtitles.
    #[serde(skip)]
    pub extras: Vec<PathBuf>,
    /// The options as they were when the link was added (or retried).
    #[serde(skip)]
    pub options: Options,
    /// Everything yt-dlp printed, for "Details".
    #[serde(skip)]
    pub log: Vec<String>,
}

const MAX_LOG: usize = 2000;

impl Job {
    /// Take in one line of output. Returns true if the row changed.
    pub fn apply(&mut self, line: Line) -> bool {
        match line {
            Line::Info(Info { title, index, count, more, .. }) => {
                self.only_first = more && self.site == Site::Other && !self.options.playlist;
                self.index = index;
                self.count = count;
                self.done = 0.0;
                self.picture_done = false;
                // A single link can turn out to hold several videos.
                self.playlist |= count.is_some_and(|n| n > 1);
                if self.playlist {
                    self.title = title;
                } else {
                    self.set_title(title);
                }
                self.progress("Downloading", None, None, None);
            }
            Line::Download { phase, percent, speed, eta } => {
                self.progress(phase, percent, speed, eta);
                let part = percent.unwrap_or(0.0) / 100.0;
                // The sound is small next to the picture. Roughly a tenth.
                let done = match phase {
                    "Downloading video" => {
                        self.picture_done = true;
                        part * 0.9
                    }
                    "Downloading audio" if self.picture_done => 0.9 + part * 0.1,
                    _ => part,
                };
                self.done = self.done.max(done);
            }
            Line::Step(name) => self.progress(name, None, None, None),
            Line::File(_) => return false, // see finish.rs
            Line::Text(text) => {
                if text.contains("has already been downloaded") {
                    self.already_there = true;
                } else if let Some(id) = progress::skipped(&text) {
                    self.skipped += 1;
                    self.skipped_id = id.into();
                } else if text.starts_with("WARNING:") && text.contains("Unable to download video subtitles") {
                    self.subtitles_refused = true;
                }
                if self.log.len() == MAX_LOG {
                    self.log.remove(0);
                }
                self.log.push(text);
                return false;
            }
        }
        true
    }

    /// Take in the title, and suggest a file name unless there is one.
    pub fn set_title(&mut self, title: String) {
        self.title = title;
        if self.name.is_empty() {
            self.name = names::suggest(&self.title);
        }
    }

    /// Take in an edited file name. Emptying the box brings the suggestion back.
    pub fn set_name(&mut self, text: &str) {
        if self.playlist {
            return;
        }
        self.name = names::typed(text);
        if self.name.is_empty() {
            self.name = names::suggest(&self.title);
        }
        if self.name.is_empty() {
            self.name = self.stem.clone();
        }
    }

    /// Something worth knowing about a download that went well.
    fn closing_note(&self) -> String {
        if self.already_there || (self.skipped > 0 && !self.playlist) {
            "Already in the folder, not downloaded again".into()
        } else if self.skipped > 0 && self.files.is_empty() {
            "Everything is already in the folder".into()
        } else if self.skipped > 0 {
            format!("Done, {} new. {} already in the folder", self.files.len(), self.skipped)
        } else if self.subtitles_refused {
            format!("Done, but {} refused some subtitles", self.source)
        } else if self.only_first {
            "Done, the first video of a list. Tick “Whole playlist” to get all of it".into()
        } else {
            String::new()
        }
    }

    fn progress(&mut self, phase: &str, percent: Option<f64>, speed: Option<f64>, eta: Option<f64>) {
        self.phase = phase.into();
        self.percent = percent;
        self.speed = speed;
        self.eta = eta;
    }

    /// The same for all of a playlist.
    fn done_of_all(&self) -> f64 {
        match (self.index, self.count) {
            (Some(index), Some(count)) if count > 1 => (index.saturating_sub(1) as f64 + self.done) / count as f64,
            _ => self.done,
        }
    }

    fn reset(&mut self) {
        self.done = 0.0;
        self.picture_done = false;
        self.past = false;
        (self.index, self.count) = (None, None);
        self.status = Status::Queued;
        self.progress("", None, None, None);
        self.hold = false;
        self.files.clear();
        self.extras.clear();
        self.stem.clear();
        self.log.clear();
        self.note.clear();
        self.already_there = false;
        self.skipped = 0;
        self.subtitles_refused = false;
        self.only_first = false;
        self.diagnosis = None;
    }

    pub fn is_active(&self) -> bool {
        matches!(self.status, Status::Queued | Status::Running)
    }
}

/// How far the downloads are together, while one is running.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Overall {
    /// The second of five.
    pub position: usize,
    pub total: usize,
    /// 0 to 1.
    pub done: f64,
}

#[derive(Default)]
pub struct Queue {
    pub jobs: Vec<Job>,
    /// Sites held back after a rate limit or "you're a bot" answer, by
    /// `Job::source`.
    pub paused: BTreeSet<String>,
    last_id: u64,
}

impl Queue {
    /// Add a link, unless the same one is already waiting or running for the
    /// same folder. Returns whether it was added.
    pub fn add(&mut self, link: Link, options: &Options, target: &str) -> bool {
        if self.jobs.iter().any(|j| j.is_active() && j.url == link.url && j.target == target) {
            return false;
        }
        self.last_id += 1;
        let playlist = options.playlist && links::is_playlist(&link);
        self.jobs.push(Job {
            id: self.last_id,
            source: link.source(),
            url: link.url,
            site: link.site,
            target: target.into(),
            status: Status::Queued,
            title: String::new(),
            name: String::new(),
            playlist,
            hold: options.check_names && !playlist,
            title_tried: false,
            phase: String::new(),
            percent: None,
            speed: None,
            eta: None,
            index: None,
            count: None,
            done: 0.0,
            picture_done: false,
            past: false,
            files: Vec::new(),
            note: String::new(),
            diagnosis: None,
            already_there: false,
            skipped: 0,
            skipped_id: String::new(),
            subtitles_refused: false,
            only_first: false,
            stem: String::new(),
            video_key: String::new(),
            extras: Vec::new(),
            options: options.clone(),
            log: Vec::new(),
        });
        true
    }

    pub fn get(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    pub fn is_running(&self) -> bool {
        self.jobs.iter().any(|j| j.status == Status::Running)
    }

    /// Counts what has ended since Sciob was last idle, what runs, and what
    /// will follow by itself. None when idle.
    pub fn overall(&self) -> Option<Overall> {
        let running = self.jobs.iter().find(|j| j.status == Status::Running)?;
        let ended = self.jobs.iter().filter(|j| !j.is_active() && !j.past).count();
        let waiting = self.jobs.iter().filter(|j| self.can_start(j)).count();
        let total = ended + 1 + waiting;
        Some(Overall { position: ended + 1, total, done: (ended as f64 + running.done_of_all()) / total as f64 })
    }

    fn can_start(&self, job: &Job) -> bool {
        job.status == Status::Queued && !job.hold && !self.paused.contains(&job.source)
    }

    /// The next waiting video to look up the title of. Without yt-dlp, only
    /// YouTube's can be. Not the one about to start: it reports its own.
    pub fn next_untitled(&self, has_engine: bool) -> Option<&Job> {
        let starting = if has_engine && !self.is_running() { self.jobs.iter().find(|j| self.can_start(j)) } else { None };
        self.jobs.iter().find(|j| {
            j.status == Status::Queued
                && !(j.playlist || j.title_tried || self.paused.contains(&j.source))
                && j.title.is_empty()
                && (has_engine || j.site == Site::YouTube)
                && starting.is_none_or(|s| s.id != j.id)
        })
    }

    /// Mark the next waiting download as running and return its id. None if
    /// one is already running, or nothing can start.
    pub fn start_next(&mut self) -> Option<u64> {
        if self.is_running() {
            return None;
        }
        let at = self.jobs.iter().position(|j| self.can_start(j))?;
        let job = &mut self.jobs[at];
        job.status = Status::Running;
        job.phase = "Starting".into();
        Some(job.id)
    }

    /// Record how a download ended.
    pub fn finish(&mut self, id: u64, status: Status, diagnosis: Option<Diagnosis>) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else { return };
        job.status = status;
        job.progress("", None, None, None);
        if diagnosis.as_ref().is_some_and(|d| d.pause_site) {
            self.paused.insert(job.source.clone());
        }
        job.diagnosis = diagnosis;
        if status == Status::Done {
            job.note = job.closing_note();
        }
        if !self.is_running() && !self.jobs.iter().any(|j| self.can_start(j)) {
            // Idle: the next downloads are counted afresh.
            self.jobs.iter_mut().filter(|j| !j.is_active()).for_each(|j| j.past = true);
        }
    }

    /// Put a failed or cancelled download back in line, with the options as
    /// they are now (they may be what needed fixing). Also lifts its site's
    /// pause: retrying is the way to find out whether the site answers again.
    pub fn retry(&mut self, id: u64, options: Options) -> bool {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id && !j.is_active()) else { return false };
        job.playlist = options.playlist && links::is_playlist(&Link { url: job.url.clone(), site: job.site });
        job.options = options;
        job.reset();
        self.paused.remove(&job.source);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(n: u32, site: Site) -> Link {
        Link { url: format!("https://x/{n}"), site }
    }

    fn queue() -> Queue {
        let mut q = Queue::default();
        for (n, site) in [(1, Site::YouTube), (2, Site::YouTube), (3, Site::Facebook)] {
            assert!(q.add(link(n, site), &Options::default(), r"D:\v"));
        }
        q
    }

    fn bot() -> Diagnosis {
        Diagnosis { title: "".into(), what: "".into(), advice: "".into(), action: "", pause_site: true }
    }

    #[test]
    fn one_at_a_time_in_order() {
        let mut q = queue();
        assert_eq!(q.start_next(), Some(1));
        assert_eq!(q.start_next(), None);
        q.finish(1, Status::Done, None);
        assert_eq!(q.start_next(), Some(2));
    }

    #[test]
    fn repeats_are_skipped_while_active() {
        let mut q = queue();
        assert!(!q.add(link(1, Site::YouTube), &Options::default(), r"D:\v"));
        assert!(q.add(link(1, Site::YouTube), &Options::default(), r"D:\other"));
        q.start_next();
        q.finish(1, Status::Done, None);
        assert!(q.add(link(1, Site::YouTube), &Options::default(), r"D:\v"));
    }

    #[test]
    fn a_paused_site_waits_while_the_other_continues() {
        let mut q = queue();
        q.start_next();
        q.finish(1, Status::Failed, Some(bot()));
        assert_eq!(q.start_next(), Some(3), "YouTube is held, Facebook goes on");
        q.finish(3, Status::Done, None);
        assert_eq!(q.start_next(), None);
        assert!(q.retry(1, Options { use_cookies: true, ..Default::default() }));
        assert_eq!(q.start_next(), Some(1));
        let job = q.get(1).unwrap();
        assert!(job.options.use_cookies && job.diagnosis.is_none());
    }

    #[test]
    fn other_sites_are_held_one_by_one() {
        let mut q = Queue::default();
        for url in ["https://a.example/1", "https://www.a.example/2", "https://b.example/1"] {
            q.add(Link { url: url.into(), site: Site::Other }, &Options::default(), r"D:\v");
        }
        q.start_next();
        q.finish(1, Status::Failed, Some(bot()));
        assert!(q.paused.contains("a.example"));
        assert_eq!(q.start_next(), Some(3));
    }

    #[test]
    fn says_when_there_is_more() {
        let note = |site: Site, playlist: bool| {
            let mut q = Queue::default();
            q.add(link(1, site), &Options { playlist, ..Default::default() }, r"D:\v");
            q.get(1).unwrap().apply(Line::Info(Info { index: Some(1), count: Some(1), more: true, ..Default::default() }));
            q.finish(1, Status::Done, None);
            q.get(1).unwrap().note.clone()
        };
        assert!(note(Site::Other, false).contains("Whole playlist"));
        assert_eq!((note(Site::Other, true), note(Site::X, false)), (String::new(), String::new()));
    }

    #[test]
    fn retry_only_when_finished() {
        let mut q = queue();
        assert!(!q.retry(2, Options::default()));
        q.start_next();
        assert!(!q.retry(1, Options::default()));
        assert!(!q.retry(99, Options::default()));
    }

    #[test]
    fn output_updates_the_row() {
        let mut q = queue();
        let job = q.get(1).unwrap();
        assert!(job.apply(info("T (Official Video)", Some((3, 12)))));
        assert_eq!((job.title.as_str(), job.index, job.playlist, job.name.as_str()), ("T (Official Video)", Some(3), true, ""));
        for i in 0..MAX_LOG + 5 {
            job.apply(Line::Text(i.to_string()));
        }
        assert_eq!(job.log.len(), MAX_LOG);
    }

    #[test]
    fn overall_progress() {
        let mut q = queue();
        assert_eq!(q.overall(), None);
        q.start_next();
        let download = |phase, percent| Line::Download { phase, percent: Some(percent), speed: None, eta: None };
        let job = q.get(1).unwrap();
        job.apply(download("Downloading video", 100.0));
        job.apply(download("Downloading audio", 0.0));
        assert_eq!(job.done, 0.9, "never goes back");
        let all = q.overall().unwrap();
        assert_eq!((all.position, all.total), (1, 3));
        assert!((all.done - 0.3).abs() < 1e-9);

        q.finish(1, Status::Done, None);
        q.get(2).unwrap().hold = true;
        assert_eq!(q.start_next(), Some(3));
        let all = q.overall().unwrap();
        assert_eq!((all.position, all.total), (2, 2), "a held download isn't counted");
        // Half of the third of four videos.
        q.get(3).unwrap().apply(info("T", Some((3, 4))));
        q.get(3).unwrap().apply(download("Downloading", 50.0));
        assert!((q.overall().unwrap().done - (1.0 + 2.5 / 4.0) / 2.0).abs() < 1e-9);

        q.finish(3, Status::Done, None);
        assert_eq!(q.overall(), None);
        q.get(2).unwrap().hold = false;
        q.start_next();
        assert_eq!(q.overall().map(|o| (o.position, o.total)), Some((1, 1)), "a new round");
    }

    fn info(title: &str, place: Option<(u64, u64)>) -> Line {
        Line::Info(Info { title: title.into(), index: place.map(|p| p.0), count: place.map(|p| p.1), ..Default::default() })
    }

    #[test]
    fn closing_notes() {
        let note = |playlist: bool, files: usize, lines: &[&str]| {
            let mut q = queue();
            let job = q.get(1).unwrap();
            job.playlist = playlist;
            job.files = vec!["f".into(); files];
            lines.iter().for_each(|l| assert!(!job.apply(Line::Text(l.to_string()))));
            q.finish(1, Status::Done, None);
            q.get(1).unwrap().note.clone()
        };
        let there = "[download] jNQXAC9IVRw: has already been recorded in the archive";
        let subs = "WARNING: Unable to download video subtitles for 'ga': HTTP Error 429: Too Many Requests";
        assert_eq!(note(false, 1, &[]), "");
        assert_eq!(note(false, 1, &[there]), "Already in the folder, not downloaded again");
        assert_eq!(note(false, 1, &["[download] x.mp4 has already been downloaded"]), "Already in the folder, not downloaded again");
        assert_eq!(note(true, 0, &[there, there]), "Everything is already in the folder");
        assert_eq!(note(true, 3, &[there]), "Done, 3 new. 1 already in the folder");
        assert_eq!(note(false, 1, &[subs]), "Done, but YouTube refused some subtitles");
    }

    #[test]
    fn names_follow_the_title_until_edited() {
        let mut q = queue();
        let job = q.get(1).unwrap();
        job.apply(info("Song (Official Video)", None));
        assert_eq!(job.name, "Song");
        job.set_name(" My: song.mp4");
        job.apply(info("Song (Official Video)", None));
        assert_eq!(job.name, "My - song");
        job.set_name("  ");
        assert_eq!(job.name, "Song", "an empty box brings the suggestion back");
    }

    #[test]
    fn held_downloads_wait_but_get_a_title() {
        let mut q = Queue::default();
        let check = Options { check_names: true, playlist: true, ..Default::default() };
        q.add(link(1, Site::Facebook), &check, r"D:\v");
        q.add(Link { url: "https://youtube.com/playlist?list=a".into(), site: Site::YouTube }, &check, r"D:\v");
        q.add(link(3, Site::YouTube), &Options::default(), r"D:\v");
        assert!(q.get(1).unwrap().hold && !q.get(2).unwrap().hold, "a playlist has no name to check");
        let next = |q: &Queue, engine| q.next_untitled(engine).map(|j| j.id);
        assert_eq!((next(&q, true), next(&q, false)), (Some(1), Some(3)));
        assert_eq!(q.start_next(), Some(2));
        q.get(1).unwrap().title_tried = true;
        assert_eq!(next(&q, true), Some(3));
        q.finish(2, Status::Done, None);
        assert_eq!(next(&q, true), None, "3 is about to start and reports its own title");
        q.get(1).unwrap().hold = false;
        assert_eq!(q.start_next(), Some(1));
    }
}
