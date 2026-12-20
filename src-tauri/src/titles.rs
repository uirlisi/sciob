//! Look up the titles of waiting videos, so that their file names can be
//! checked before the download starts. Runs on its own thread.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::cookies::TempCookies;
use crate::download::{self, Control};
use crate::links::{Link, Site};
use crate::progress::{self, Line};
use crate::queue::{Job, Status};
use crate::tools::system_exe;
use crate::{args, engine, names, queue_changed, AppState};

struct Task {
    job: Job,
    control: Arc<Control>,
    /// None while yt-dlp is missing or being updated.
    exe: Option<PathBuf>,
    cookies: String,
    cookies_dir: PathBuf,
    name: String,
}

pub fn run(app: &AppHandle) {
    loop {
        let task = wait_for_task(app);
        let title = look_up(&task);
        {
            let state = app.state::<AppState>();
            let mut inner = state.lock();
            inner.looking_up = None;
            if let Some(job) = inner.queue.get(task.job.id).filter(|_| !task.control.is_cancelled()) {
                job.title_tried = true;
                if let Some(title) = title {
                    job.set_title(title);
                }
            }
        }
        queue_changed(app);
    }
}

fn wait_for_task(app: &AppHandle) -> Task {
    let state = app.state::<AppState>();
    let mut inner = state.lock();
    loop {
        let exe = Some(engine::exe_path(&inner.data_dir)).filter(|e| !inner.engine_busy && e.is_file());
        if let Some(job) = inner.queue.next_untitled(exe.is_some()).cloned() {
            debug_assert!(job.status == Status::Queued);
            let control = Arc::new(Control::default());
            inner.looking_up = Some((job.id, control.clone()));
            return Task {
                control,
                exe,
                cookies: inner.settings.cookies_path(job.site).to_string(),
                cookies_dir: inner.data_dir.join("tmp"),
                name: format!("{}-{}-title", inner.session, job.id),
                job,
            };
        }
        inner = state.wait(inner);
    }
}

fn look_up(task: &Task) -> Option<String> {
    // YouTube's public title service takes a fraction of a second. With extra
    // options, yt-dlp does it: one of them may be a proxy to go through.
    if task.job.site == Site::YouTube && task.job.options.extra.trim().is_empty() {
        let args = args::youtube_title(&task.job.url);
        let mut text = String::new();
        let code = download::run(&system_exe("curl.exe"), &args, &task.control, &mut |l| text.push_str(l));
        let title = serde_json::from_str::<Value>(&text).ok().and_then(|v| v["title"].as_str().map(String::from));
        if code == Ok(0) && title.is_some() {
            return title;
        }
    }
    let exe = task.exe.as_ref().filter(|_| !task.control.is_cancelled())?;
    let cookies = if task.job.options.use_cookies && !task.cookies.is_empty() {
        Some(TempCookies::create(&task.cookies, task.job.site, &task.cookies_dir, &task.name).ok()?)
    } else {
        None
    };
    let link = Link { url: task.job.url.clone(), site: task.job.site };
    let args = args::title(&link, &task.job.options, cookies.as_ref().map(|c| c.0.as_path())).ok()?;
    let mut found = None;
    // A failure isn't reported here: the download explains it better.
    let _ = download::run(exe, &args, &task.control, &mut |line| {
        if let Line::Info(info) = progress::parse(line) {
            found.get_or_insert(info);
        }
    });
    found.filter(|i| !i.title.is_empty() && !names::is_placeholder(&i.title, &i.id)).map(|i| i.title)
}
