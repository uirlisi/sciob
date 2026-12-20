//! Sciob: a small window around yt-dlp for videos from YouTube, Facebook and a few other sites.
//!
//! Most modules hold plain logic and don't depend on Tauri, so `cargo test`
//! covers them. `worker` runs the downloads, `commands` is the thin layer the
//! web page calls into, and this file wires everything together.

mod commands;
mod finish;
mod titles;
mod worker;

pub mod args;
pub mod cookies;
pub mod diagnose;
pub mod download;
pub mod engine;
pub mod job;
pub mod library;
pub mod links;
pub mod names;
pub mod progress;
pub mod queue;
pub mod settings;
pub mod tools;

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use serde::Serialize;
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

use download::Control;
use library::Library;
use queue::{Job, Queue};
use settings::Settings;

/// Everything the commands and the worker thread share, behind one lock.
/// Hold the lock only briefly: never while running a program.
pub struct Inner {
    pub settings: Settings,
    pub queue: Queue,
    /// The app's data folder (settings.json, bin\yt-dlp.exe, tmp).
    pub data_dir: PathBuf,
    /// The user's Downloads folder, until they choose another.
    pub downloads_dir: String,
    /// Tells this session's unfinished files from those of an earlier one.
    pub session: u64,
    /// yt-dlp.exe is being installed or updated: start nothing meanwhile.
    pub engine_busy: bool,
    /// The running download's id, and the handle that can stop it.
    pub current: Option<(u64, Arc<Control>)>,
    /// The same for the download whose title is being looked up.
    pub looking_up: Option<(u64, Arc<Control>)>,
    /// Which videos were downloaded, and where they are.
    pub library: Library,
}

impl Inner {
    pub fn target(&self) -> String {
        if self.settings.target.is_empty() { self.downloads_dir.clone() } else { self.settings.target.clone() }
    }

    pub fn save(&self) -> Result<(), String> {
        settings::save(&self.data_dir.join("settings.json"), &self.settings)
            .map_err(|e| format!("The settings couldn't be saved: {e}"))
    }

    pub fn temp_dir(&self, job: &Job) -> PathBuf {
        download::temp_dir(&job.target, &format!("{}-{}", self.session, job.id))
    }

    /// The unfinished files of failed downloads, kept so Retry can resume.
    pub fn leftovers(&self) -> Vec<PathBuf> {
        self.queue.jobs.iter().filter(|j| !j.is_active()).map(|j| self.temp_dir(j)).collect()
    }
}

/// Tauri "managed state": one instance, reachable from every command.
pub struct AppState {
    inner: Mutex<Inner>,
    /// Wakes the worker threads when there may be something to do.
    wake: Condvar,
}

impl AppState {
    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        // A poisoned lock means a thread panicked mid-update. The data is
        // still usable, so carry on rather than take the app down.
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Sleep until something changes. Releases the lock while sleeping and
    /// takes it back on waking.
    pub fn wait<'a>(&self, guard: MutexGuard<'a, Inner>) -> MutexGuard<'a, Inner> {
        self.wake.wait(guard).unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The whole list, sent to the page whenever its structure changes.
/// (Progress of a single row goes out as a "job" event instead.)
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueView {
    jobs: Vec<Job>,
    paused: Vec<String>,
    /// The running download is number `position` of `total`; 0 when idle.
    position: usize,
    total: usize,
}

impl QueueView {
    pub fn of(inner: &Inner) -> QueueView {
        let paused = inner.queue.paused.iter().cloned().collect();
        let overall = inner.queue.overall().unwrap_or_default();
        QueueView { jobs: inner.queue.jobs.clone(), paused, position: overall.position, total: overall.total }
    }
}

/// Tell the page about the list, and the worker that it may have work.
pub fn queue_changed(app: &AppHandle) {
    let state = app.state::<AppState>();
    let view = QueueView::of(&state.lock());
    let _ = app.emit("queue", view);
    state.wake.notify_all();
    show_on_taskbar(app);
}

/// Overall progress on the app's taskbar button.
pub fn show_on_taskbar(app: &AppHandle) {
    let overall = app.state::<AppState>().lock().queue.overall();
    let (status, percent) = match overall {
        None => (ProgressBarStatus::None, 0),
        // Nothing to measure yet: a bar that moves.
        Some(o) if o.done <= 0.0 => (ProgressBarStatus::Indeterminate, 0),
        Some(o) => (ProgressBarStatus::Normal, (o.done * 100.0) as u64),
    };
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_progress_bar(ProgressBarState { status: Some(status), progress: Some(percent) });
    }
}

pub fn to_tauri_theme(theme: &str) -> Option<tauri::Theme> {
    match theme {
        "dark" => Some(tauri::Theme::Dark),
        "light" => Some(tauri::Theme::Light),
        _ => None,
    }
}

/// Bring the main window up, once.
pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if !window.is_visible().unwrap_or(true) {
            let _ = window.show();
            let _ = window.set_focus();
        }
    }
}

pub fn run() {
    // A test run (SCIOB_DATA_DIR set) gets its own app identifier, so it
    // doesn't share webview data with the installed app.
    let test_dir = settings::test_data_dir();
    let mut context = tauri::generate_context!();
    if test_dir.is_some() {
        context.config_mut().identifier.push_str(".test");
    }

    tauri::Builder::default()
        .setup(move |app| {
            let data_dir = match test_dir {
                Some(dir) => dir,
                None => app.path().app_local_data_dir()?,
            };
            let downloads = app.path().download_dir().or_else(|_| app.path().home_dir())?;
            let settings = settings::load(&data_dir.join("settings.json"));
            let theme = settings.theme.clone();
            let session = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_secs()).unwrap_or(0);
            let library = Library::load(data_dir.join("downloads.json"));
            app.manage(AppState {
                inner: Mutex::new(Inner {
                    settings,
                    queue: Queue::default(),
                    data_dir,
                    downloads_dir: downloads.to_string_lossy().into_owned(),
                    session,
                    engine_busy: false,
                    current: None,
                    looking_up: None,
                    library,
                }),
                wake: Condvar::new(),
            });

            let window = app.get_webview_window("main").expect("main window is defined in tauri.conf.json");
            // A theme chosen in the app overrides Windows' setting, for the
            // title bar and the page alike.
            window.set_theme(to_tauri_theme(&theme))?;

            let handle = app.handle().clone();
            std::thread::spawn(move || worker::run(&handle));
            let handle = app.handle().clone();
            std::thread::spawn(move || titles::run(&handle));
            // The page shows the window once it has drawn itself (no white
            // flash). If the page fails to load, show it anyway after a while.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(3));
                show_main_window(&handle);
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.app_handle().state::<AppState>();
                let inner = state.lock();
                if inner.engine_busy || inner.queue.jobs.iter().any(Job::is_active) {
                    // The page asks, and calls `quit` if the answer is yes.
                    api.prevent_close();
                    let _ = window.emit("confirm-close", ());
                } else {
                    inner.leftovers().iter().for_each(|dir| download::remove_temp(dir));
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::init,
            commands::show_window,
            commands::set_theme,
            commands::set_options,
            commands::pick_target,
            commands::set_target,
            commands::toggle_favorite,
            commands::forget_folder,
            commands::open_target,
            commands::check_setup,
            commands::install_engine,
            commands::update_engine,
            commands::install_tool,
            commands::pick_cookies,
            commands::clear_cookies,
            commands::add_links,
            commands::set_name,
            commands::start_jobs,
            commands::cancel_job,
            commands::retry_job,
            commands::remove_job,
            commands::clear_finished,
            commands::resume_site,
            commands::reveal_job,
            commands::job_log,
            commands::quit,
        ])
        .run(context)
        .expect("error while running Sciob");
}
