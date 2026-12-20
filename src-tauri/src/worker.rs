//! The thread that runs the downloads, one after another.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use tauri::{AppHandle, Emitter, Manager};

use crate::args::{self, Places};
use crate::cookies::TempCookies;
use crate::diagnose::{self, Context, Diagnosis};
use crate::download::{self, Control, TEMP_DIR};
use crate::finish::{self, Finisher};
use crate::links::{Link, Site};
use crate::progress::{self, Line};
use crate::queue::{Job, Status};
use crate::{engine, queue_changed, show_on_taskbar, tools, AppState};

/// How often a row's progress is sent to the page.
const PROGRESS_EVERY: Duration = Duration::from_millis(150);

/// What one download needs, copied out of the shared state so that the lock
/// is free while it runs.
struct Task {
    job: Job,
    control: Arc<Control>,
    exe: PathBuf,
    temp: PathBuf,
    cookies: String,
    cookies_dir: PathBuf,
    name: String,
}

pub fn run(app: &AppHandle) {
    clean_up_old_files(app);
    loop {
        let task = wait_for_task(app);
        queue_changed(app);
        let (status, diagnosis) = download(app, &task);
        if status != Status::Failed {
            download::remove_temp(&task.temp);
        }
        {
            let state = app.state::<AppState>();
            let mut inner = state.lock();
            inner.current = None;
            inner.queue.finish(task.job.id, status, diagnosis);
        }
        if status == Status::Done {
            // The name may have been edited while the file was being moved.
            // If this fails, the row shows the name the file has.
            let _ = finish::rename(app, task.job.id);
        }
        queue_changed(app);
    }
}

/// Sleep until a download can start.
fn wait_for_task(app: &AppHandle) -> Task {
    let state = app.state::<AppState>();
    let mut inner = state.lock();
    loop {
        let exe = engine::exe_path(&inner.data_dir);
        if !inner.engine_busy && exe.is_file() {
            if let Some(id) = inner.queue.start_next() {
                let control = Arc::new(Control::default());
                inner.current = Some((id, control.clone()));
                let job = inner.queue.get(id).expect("start_next returned it").clone();
                return Task {
                    control,
                    exe,
                    temp: inner.temp_dir(&job),
                    cookies: inner.settings.cookies_path(job.site).to_string(),
                    cookies_dir: inner.data_dir.join("tmp"),
                    name: format!("{}-{id}", inner.session),
                    job,
                };
            }
        }
        inner = state.wait(inner);
    }
}

/// Add a line to the job's log or row. Returns the row if it changed.
fn apply(app: &AppHandle, id: u64, line: Line) -> Option<Job> {
    let state = app.state::<AppState>();
    let mut inner = state.lock();
    let job = inner.queue.get(id)?;
    job.apply(line).then(|| job.clone())
}

fn download(app: &AppHandle, task: &Task) -> (Status, Option<Diagnosis>) {
    let job = &task.job;
    let log = |text: String| {
        apply(app, job.id, Line::Text(text));
    };
    let use_cookies = job.options.use_cookies && !task.cookies.is_empty();
    let failed = || {
        let cx = Context { site: job.site, name: &job.source, used_cookies: use_cookies, have_cookies: !task.cookies.is_empty() };
        let state = app.state::<AppState>();
        let log = state.lock().queue.get(job.id).map(|j| j.log.clone()).unwrap_or_default();
        (Status::Failed, Some(diagnose::diagnose(&log, cx)))
    };

    if let Err(e) = std::fs::create_dir_all(&job.target) {
        log(format!("ERROR: unable to create directory {}: {e}", job.target));
        return failed();
    }
    // Deleted when this function returns, whichever way it does.
    let cookies = if use_cookies {
        match TempCookies::create(&task.cookies, job.site, &task.cookies_dir, &task.name) {
            Ok(temp) => Some(temp),
            Err(e) => {
                log(format!("ERROR: the cookies file couldn't be read: {e}"));
                return (Status::Failed, Some(diagnose::cookies_unreadable(job.site)));
            }
        }
    } else {
        None
    };
    let (deno, ffmpeg) = (tools::find_deno(), tools::find_ffmpeg());
    let mut finisher = Finisher {
        app,
        job,
        done: task.temp.join("done"),
        known: finish::known(app, job),
        items: HashMap::new(),
        reported: Vec::new(),
    };
    let archive = if job.options.overwrite { None } else { write_archive(task, &finisher.known) };
    let (done, parts) = (finisher.done.clone(), task.temp.join("parts"));
    let places = Places {
        done: &done,
        temp: &parts,
        archive: archive.as_deref(),
        cookies: cookies.as_ref().map(|c| c.0.as_path()),
        deno: deno.as_deref(),
        ffmpeg: ffmpeg.as_deref(),
    };
    let link = Link { url: job.url.clone(), site: job.site };
    let args = match args::build(&link, &job.options, &places) {
        Ok(args) => args,
        Err(e) => {
            log(format!("yt-dlp: error: {e}"));
            return failed();
        }
    };

    let mut last_sent: Option<Instant> = None;
    let mut last_phase = String::new();
    let mut not_moved = None;
    let result = download::run(&task.exe, &args, &task.control, &mut |text| {
        let line = progress::parse(text);
        match &line {
            Line::File(path) => finisher.reported.push(path.into()),
            // The next video of a playlist begins, so the last one is ready.
            Line::Info(info) => {
                not_moved = finisher.publish(false).err().or(not_moved.take());
                finisher.items.insert(info.stem.clone(), info.clone());
            }
            _ => {}
        }
        let Some(row) = apply(app, job.id, line) else { return };
        // Progress comes many times a second. Send a new phase at once, and
        // the rest at a pace the eye can follow.
        if row.phase != last_phase || last_sent.is_none_or(|t| t.elapsed() >= PROGRESS_EVERY) {
            last_phase = row.phase.clone();
            last_sent = Some(Instant::now());
            let _ = app.emit("job", row);
            show_on_taskbar(app);
        }
    });

    let code = match result {
        Ok(code) => code,
        Err(e) => {
            log(format!("ERROR: {e}"));
            return failed();
        }
    };
    let not_moved = finisher.publish(code == 0).err().or(not_moved);
    let anything = {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        inner.queue.get(job.id).is_some_and(|j| {
            if j.skipped > 0 && !j.playlist && j.files.is_empty() {
                // Show the file that's there, so it can be opened or renamed.
                if let Some((key, path)) = finish::find_known(&finisher.known, j.site, &j.skipped_id) {
                    j.stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    j.name = j.stem.clone();
                    j.video_key = key.clone();
                    j.files.push(path.to_string_lossy().into_owned());
                }
            }
            !j.files.is_empty() || j.skipped > 0
        })
    };
    if let Some(e) = not_moved {
        log(format!("ERROR: {e}"));
        return failed();
    }
    if code == 0 && anything {
        return (Status::Done, None);
    }
    if task.control.is_cancelled() {
        return (Status::Cancelled, None);
    }
    if code == 0 {
        log("ERROR: yt-dlp finished without downloading a file.".into());
    }
    failed()
}

/// The videos already in the folder, in the format yt-dlp reads to skip them.
fn write_archive(task: &Task, known: &HashMap<String, PathBuf>) -> Option<PathBuf> {
    if known.is_empty() {
        return None;
    }
    let lines: String = if task.job.site == Site::Other {
        // These have the name in front already. Those without it are guesses
        // from file names, which don't tell the site.
        known.keys().filter(|key| key.contains(' ')).map(|key| format!("{key}\n")).collect()
    } else {
        task.job.site.extractors().iter().flat_map(|name| known.keys().map(move |id| format!("{name} {id}\n"))).collect()
    };
    let file = task.temp.join("skip.txt");
    std::fs::create_dir_all(&task.temp).and_then(|()| std::fs::write(&file, lines)).ok()?;
    Some(file)
}

/// Remove what a crash may have left behind: copies of cookies files, and
/// unfinished downloads older than a day in the folders Sciob knows. (Newer
/// ones could belong to another Sciob window.)
fn clean_up_old_files(app: &AppHandle) {
    let (tmp, folders) = {
        let state = app.state::<AppState>();
        let inner = state.lock();
        let mut folders = vec![inner.target()];
        folders.extend(inner.settings.favorites.iter().chain(&inner.settings.recents).cloned());
        (inner.data_dir.join("tmp"), folders)
    };
    let _ = std::fs::remove_dir_all(tmp);
    let day_ago = SystemTime::now() - Duration::from_secs(86_400);
    for folder in folders {
        let Ok(entries) = std::fs::read_dir(Path::new(&folder).join(TEMP_DIR)) else { continue };
        for entry in entries.flatten() {
            let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < day_ago);
            if old {
                download::remove_temp(&entry.path());
            }
        }
    }
}
