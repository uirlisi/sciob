//! The commands the web page can call (`invoke("name", {...})`).
//!
//! Two rules keep the window responsive:
//! - every command is `async`, so it never runs on the main (UI) thread;
//! - anything that touches the disk, runs a program or opens a dialog runs
//!   inside `blocking(...)`, on a thread pool meant for blocking work.
//!
//! Commands that open something in Explorer take a download's id or the
//! current folder, never a path, so the page can't open other files.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Map, Value};
use tauri::{AppHandle, Manager, WebviewWindow};

use crate::cookies::{self, CookieStatus};
use crate::links::{self, Rejected, Site};
use crate::queue::Status;
use crate::settings::Options;
use crate::tools::{self, command, run};
use crate::{args, download, engine, finish, queue_changed, AppState, Inner, QueueView};

type CmdResult<T> = Result<T, String>;

/// Run `work` on the blocking thread pool and wait for it without blocking.
///
/// `move` closures take ownership of what they use, and `'static` means they
/// borrow nothing, which is what lets them run on another thread. That's why
/// commands pass in an owned `AppHandle` (a cheap, cloneable handle to the
/// app) rather than borrowed state.
async fn blocking<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&AppHandle) -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(move || work(&app)).await.map_err(|e| e.to_string())?
}

// ------------------------------------------------------------------ window

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitView {
    options: Options,
    folders: FoldersView,
    queue: QueueView,
    /// "light" / "dark" once picked; "" = follow Windows.
    theme: String,
    /// Sciob's own version, from tauri.conf.json.
    version: String,
}

#[tauri::command]
pub async fn init(app: AppHandle) -> CmdResult<InitView> {
    blocking(app, |app| {
        let folders = folders_view(app);
        let state = app.state::<AppState>();
        let inner = state.lock();
        Ok(InitView {
            options: inner.settings.options.clone(),
            folders,
            queue: QueueView::of(&inner),
            theme: inner.settings.theme.clone(),
            version: app.package_info().version.to_string(),
        })
    })
    .await
}

/// Called by the page once it has drawn itself, to avoid a white flash.
#[tauri::command]
pub async fn show_window(app: AppHandle) -> CmdResult<()> {
    crate::show_main_window(&app);
    Ok(())
}

/// "light" or "dark"; anything else follows Windows.
#[tauri::command]
pub async fn set_theme(app: AppHandle, window: WebviewWindow, theme: String) -> CmdResult<()> {
    let known = crate::to_tauri_theme(&theme);
    window.set_theme(known).map_err(|e| e.to_string())?;
    let theme = if known.is_some() { theme } else { String::new() };
    change_settings(app, move |inner| inner.settings.theme = theme).await
}

/// Change the shared state and save the settings.
async fn change_settings(app: AppHandle, change: impl FnOnce(&mut Inner) + Send + 'static) -> CmdResult<()> {
    blocking(app, move |app| {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        change(&mut inner);
        inner.save()
    })
    .await
}

/// Change download options (any subset of the keys).
#[tauri::command]
pub async fn set_options(app: AppHandle, patch: Map<String, Value>) -> CmdResult<()> {
    change_settings(app, move |inner| inner.settings.options = inner.settings.options.patched(&patch)).await
}

// ----------------------------------------------------------------- folders

#[derive(Serialize)]
pub struct Folder {
    path: String,
    exists: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoldersView {
    target: Folder,
    is_favorite: bool,
    favorites: Vec<Folder>,
    /// Without those that are favorites.
    recents: Vec<Folder>,
}

fn folders_view(app: &AppHandle) -> FoldersView {
    let (target, settings) = {
        let state = app.state::<AppState>();
        let inner = state.lock();
        (inner.target(), inner.settings.clone())
    };
    // Outside the lock: a disconnected network drive can take seconds.
    let folder = |path: String| Folder { exists: Path::new(&path).is_dir(), path };
    FoldersView {
        is_favorite: settings.is_favorite(&target),
        target: folder(target),
        recents: settings.recents.iter().filter(|p| !settings.is_favorite(p)).cloned().map(folder).collect(),
        favorites: settings.favorites.into_iter().map(folder).collect(),
    }
}

async fn change_folders(app: AppHandle, change: impl FnOnce(&mut Inner) + Send + 'static) -> CmdResult<FoldersView> {
    change_settings(app.clone(), change).await?;
    blocking(app, |app| Ok(folders_view(app))).await
}

/// "Browse…". None if the picker was cancelled.
#[tauri::command]
pub async fn pick_target(app: AppHandle, window: WebviewWindow) -> CmdResult<Option<FoldersView>> {
    let picked = blocking(app.clone(), move |app| {
        let current = app.state::<AppState>().lock().target();
        let mut dialog = rfd::FileDialog::new().set_parent(&window).set_title("Choose where to save videos");
        if Path::new(&current).is_dir() {
            dialog = dialog.set_directory(&current);
        }
        Ok(dialog.pick_folder())
    })
    .await?;
    let Some(dir) = picked else { return Ok(None) };
    let dir = dir.to_string_lossy().into_owned();
    change_folders(app, move |inner| {
        inner.settings.add_recent(&dir);
        inner.settings.target = dir;
    })
    .await
    .map(Some)
}

/// Switch to a folder from the favorites or recent list.
#[tauri::command]
pub async fn set_target(app: AppHandle, path: String) -> CmdResult<FoldersView> {
    change_folders(app, move |inner| {
        if inner.settings.knows(&path) {
            inner.settings.target = path;
        }
    })
    .await
}

/// The star: add the current folder to the favorites, or take it out.
#[tauri::command]
pub async fn toggle_favorite(app: AppHandle) -> CmdResult<FoldersView> {
    change_folders(app, |inner| {
        let target = inner.target();
        inner.settings.toggle_favorite(&target);
        // Out of the favorites shouldn't mean gone from the list.
        inner.settings.add_recent(&target);
    })
    .await
}

/// Take a folder off the lists. The folder itself isn't touched.
#[tauri::command]
pub async fn forget_folder(app: AppHandle, path: String) -> CmdResult<FoldersView> {
    change_folders(app, move |inner| inner.settings.forget(&path)).await
}

fn open_folder(dir: &str) -> CmdResult<()> {
    if !Path::new(dir).is_dir() {
        return Err(format!("This folder doesn't exist:\n{dir}"));
    }
    command("explorer").arg(dir).spawn().map(|_| ()).map_err(|e| format!("Couldn't open {dir}:\n{e}"))
}

#[tauri::command]
pub async fn open_target(app: AppHandle) -> CmdResult<()> {
    blocking(app, |app| {
        let target = app.state::<AppState>().lock().target();
        open_folder(&target)
    })
    .await
}

// ------------------------------------------------------------------- setup

#[derive(Serialize)]
pub struct CookiesView {
    site: Site,
    name: &'static str,
    path: String,
    status: CookieStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupView {
    /// Version numbers; None = missing.
    engine: Option<String>,
    /// The newest stable yt-dlp, if it's newer than the installed one.
    engine_update: Option<String>,
    deno: Option<String>,
    ffmpeg: Option<String>,
    cookies: Vec<CookiesView>,
}

/// Look at everything Sciob relies on. Takes a few seconds.
#[tauri::command]
pub async fn check_setup(app: AppHandle) -> CmdResult<SetupView> {
    blocking(app, |app| {
        let (exe, settings) = {
            let state = app.state::<AppState>();
            let inner = state.lock();
            (engine::exe_path(&inner.data_dir), inner.settings.clone())
        };
        // Each check waits on a program or the network, so run them side by
        // side. A thread scope may borrow local variables: all its threads
        // end before the scope does.
        let (engine, latest, deno, ffmpeg) = std::thread::scope(|s| {
            let engine = s.spawn(|| engine::version(&exe));
            let latest = s.spawn(engine::latest_version);
            let version = |exe: Option<std::path::PathBuf>, flag: &str| {
                exe.map(|e| tools::version_of(&e, flag).unwrap_or_else(|| "unknown version".into()))
            };
            let deno = s.spawn(move || version(tools::find_deno(), "--version"));
            let ffmpeg = s.spawn(move || version(tools::find_ffmpeg(), "-version"));
            (
                engine.join().unwrap_or_default(),
                latest.join().unwrap_or_default(),
                deno.join().unwrap_or_default(),
                ffmpeg.join().unwrap_or_default(),
            )
        });
        let cookies = |site: Site| {
            let path = settings.cookies_path(site).to_string();
            CookiesView { site, name: site.name(), status: cookies::check(&path, site), path }
        };
        Ok(SetupView {
            engine_update: latest.filter(|l| engine.as_ref().is_some_and(|e| engine::is_older(e, l))),
            engine,
            deno,
            ffmpeg,
            cookies: Site::WITH_COOKIES.into_iter().map(cookies).collect(),
        })
    })
    .await
}

/// Do something to yt-dlp.exe while no download can use it.
async fn with_idle_engine(
    app: AppHandle,
    work: impl FnOnce(&Path) -> CmdResult<String> + Send + 'static,
) -> CmdResult<String> {
    blocking(app, move |app| {
        let state = app.state::<AppState>();
        let (data_dir, looking_up) = {
            let mut inner = state.lock();
            if inner.engine_busy {
                return Err("yt-dlp is already being updated.".into());
            }
            if inner.queue.is_running() {
                return Err("A download is running. Update yt-dlp when it has finished.".into());
            }
            inner.engine_busy = true;
            (inner.data_dir.clone(), inner.looking_up.clone())
        };
        // A title lookup may use yt-dlp.exe too. It's done again afterwards.
        if let Some((id, control)) = looking_up {
            control.cancel();
            for _ in 0..100 {
                if state.lock().looking_up.as_ref().is_none_or(|(now, _)| *now != id) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let result = work(&data_dir);
        state.lock().engine_busy = false;
        queue_changed(app); // waiting downloads can start now
        result
    })
    .await
}

/// Download yt-dlp.exe. Returns its version.
#[tauri::command]
pub async fn install_engine(app: AppHandle) -> CmdResult<String> {
    with_idle_engine(app, engine::install).await
}

#[tauri::command]
pub async fn update_engine(app: AppHandle, nightly: bool) -> CmdResult<String> {
    with_idle_engine(app, move |data_dir| engine::update(&engine::exe_path(data_dir), nightly)).await
}

/// Install Deno or FFmpeg with winget, Windows' package manager.
#[tauri::command]
pub async fn install_tool(app: AppHandle, name: String) -> CmdResult<()> {
    blocking(app, move |_| {
        let (id, found): (&str, fn() -> Option<std::path::PathBuf>) = match name.as_str() {
            "deno" => ("DenoLand.Deno", tools::find_deno),
            "ffmpeg" => ("Gyan.FFmpeg", tools::find_ffmpeg),
            _ => return Err("Unknown tool.".into()),
        };
        let args = [
            "install", "--id", id, "-e", "--source", "winget", "--accept-source-agreements",
            "--accept-package-agreements", "--disable-interactivity",
        ];
        let out = run("winget", &args, Duration::from_secs(1200));
        if found().is_some() {
            return Ok(());
        }
        Err(format!(
            "winget couldn't install it. You can try in a terminal:\nwinget install {id}\n\n{}",
            out.tail()
        ))
    })
    .await
}

/// "Choose file…" for a site's cookies. False if the picker was cancelled.
#[tauri::command]
pub async fn pick_cookies(app: AppHandle, window: WebviewWindow, site: Site) -> CmdResult<bool> {
    let picked = blocking(app.clone(), move |_| {
        Ok(rfd::FileDialog::new()
            .set_parent(&window)
            .set_title(format!("Choose the {} cookies file", site.name()))
            .add_filter("Cookies file (*.txt)", &["txt"])
            .pick_file())
    })
    .await?;
    let Some(file) = picked else { return Ok(false) };
    let file = file.to_string_lossy().into_owned();
    change_settings(app, move |inner| inner.settings.set_cookies_path(site, file)).await?;
    Ok(true)
}

/// Stop using a cookies file. The file itself isn't touched.
#[tauri::command]
pub async fn clear_cookies(app: AppHandle, site: Site) -> CmdResult<()> {
    change_settings(app, move |inner| inner.settings.set_cookies_path(site, String::new())).await
}

// --------------------------------------------------------------- downloads

#[derive(Serialize)]
pub struct AddResult {
    added: usize,
    /// Links already waiting or running.
    repeats: usize,
    rejected: Vec<Rejected>,
    /// yt-dlp.exe isn't there yet, so nothing will start.
    #[serde(rename = "needsEngine")]
    needs_engine: bool,
}

#[tauri::command]
pub async fn add_links(app: AppHandle, text: String) -> CmdResult<AddResult> {
    blocking(app, move |app| {
        let result = {
            let state = app.state::<AppState>();
            let mut inner = state.lock();
            let options = inner.settings.options.clone();
            args::split_extra(&options.extra)?; // report a typing error right away
            let target = inner.target();
            let (found, rejected) = links::parse(&text, options.playlist, options.other_sites);
            let total = found.len();
            let added = found.into_iter().filter(|l| inner.queue.add(l.clone(), &options, &target)).count();
            if added > 0 {
                inner.settings.add_recent(&target);
                let _ = inner.save(); // not worth stopping a download for
            }
            let needs_engine = !engine::exe_path(&inner.data_dir).is_file();
            AddResult { added, repeats: total - added, rejected, needs_engine }
        };
        queue_changed(app);
        Ok(result)
    })
    .await
}

/// The name box: use this file name, or rename the file if it's finished.
#[tauri::command]
pub async fn set_name(app: AppHandle, id: u64, name: String) -> CmdResult<()> {
    blocking(app, move |app| {
        let done = {
            let state = app.state::<AppState>();
            let mut inner = state.lock();
            let Some(job) = inner.queue.get(id) else { return Ok(()) };
            job.set_name(&name);
            job.status == Status::Done
        };
        // Before that, the name is used once the download finishes.
        let result = if done { finish::rename(app, id) } else { Ok(()) };
        queue_changed(app);
        result
    })
    .await
}

/// The names are fine: let one held download start, or all of them.
#[tauri::command]
pub async fn start_jobs(app: AppHandle, id: Option<u64>) -> CmdResult<()> {
    for job in &mut app.state::<AppState>().lock().queue.jobs {
        if id.is_none_or(|id| job.id == id) {
            job.hold = false;
        }
    }
    queue_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn cancel_job(app: AppHandle, id: u64) -> CmdResult<()> {
    blocking(app, move |app| {
        let state = app.state::<AppState>();
        let leftover = {
            let mut inner = state.lock();
            if let Some((_, control)) = inner.looking_up.as_ref().filter(|(looking, _)| *looking == id) {
                control.cancel();
            }
            match &inner.current {
                // Running: stop it, and the worker records the rest.
                Some((current, control)) if *current == id => {
                    control.cancel();
                    None
                }
                _ => {
                    let dir = inner.queue.get(id).filter(|j| j.status == Status::Queued).cloned();
                    let dir = dir.map(|j| inner.temp_dir(&j));
                    if dir.is_some() {
                        inner.queue.finish(id, Status::Cancelled, None);
                    }
                    dir
                }
            }
        };
        if let Some(dir) = leftover {
            download::remove_temp(&dir);
        }
        queue_changed(app);
        Ok(())
    })
    .await
}

/// Try again with the options as they are now. `with_cookies` also turns
/// cookies on, for this download only.
#[tauri::command]
pub async fn retry_job(app: AppHandle, id: u64, with_cookies: bool) -> CmdResult<()> {
    {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        let mut options = inner.settings.options.clone();
        options.use_cookies |= with_cookies;
        inner.queue.retry(id, options);
    }
    queue_changed(&app);
    Ok(())
}

/// Take finished rows off the list (downloaded files stay).
async fn remove_rows(
    app: AppHandle,
    which: impl Fn(&crate::queue::Job) -> bool + Send + 'static,
) -> CmdResult<()> {
    blocking(app, move |app| {
        let dirs: Vec<_> = {
            let state = app.state::<AppState>();
            let mut inner = state.lock();
            let goes = |j: &crate::queue::Job| !j.is_active() && which(j);
            let dirs = inner.queue.jobs.iter().filter(|j| goes(j)).map(|j| inner.temp_dir(j)).collect();
            inner.queue.jobs.retain(|j| !goes(j));
            dirs
        };
        dirs.iter().for_each(|dir| download::remove_temp(dir));
        queue_changed(app);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn remove_job(app: AppHandle, id: u64) -> CmdResult<()> {
    remove_rows(app, move |j| j.id == id).await
}

/// "Clear finished": failed downloads stay until dealt with.
#[tauri::command]
pub async fn clear_finished(app: AppHandle) -> CmdResult<()> {
    remove_rows(app, |j| j.status != Status::Failed).await
}

/// Go on with a site that was held back.
#[tauri::command]
pub async fn resume_site(app: AppHandle, source: String) -> CmdResult<()> {
    app.state::<AppState>().lock().queue.paused.remove(&source);
    queue_changed(&app);
    Ok(())
}

/// "Show in folder": select the download in Explorer, or open its folder.
#[tauri::command]
pub async fn reveal_job(app: AppHandle, id: u64) -> CmdResult<()> {
    blocking(app, move |app| {
        let (target, file) = {
            let state = app.state::<AppState>();
            let mut inner = state.lock();
            let job = inner.queue.get(id).ok_or("That download is no longer in the list.")?;
            (job.target.clone(), job.files.last().cloned())
        };
        let Some(file) = file.filter(|f| Path::new(f).is_file()) else { return open_folder(&target) };
        use std::os::windows::process::CommandExt;
        // raw_arg: Explorer wants exactly /select,"path" (no extra quoting).
        command("explorer")
            .raw_arg(format!("/select,\"{file}\""))
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Couldn't open {file}:\n{e}"))
    })
    .await
}

/// Everything yt-dlp printed for a download.
#[tauri::command]
pub async fn job_log(app: AppHandle, id: u64) -> CmdResult<String> {
    let state = app.state::<AppState>();
    let mut inner = state.lock();
    Ok(inner.queue.get(id).map(|j| j.log.join("\n")).unwrap_or_default())
}

/// Quit although downloads are waiting or running: cancel, give yt-dlp a
/// moment to stop, delete unfinished files, exit.
#[tauri::command]
pub async fn quit(app: AppHandle) -> CmdResult<()> {
    blocking(app, |app| {
        let state = app.state::<AppState>();
        {
            let mut inner = state.lock();
            let waiting: Vec<u64> =
                inner.queue.jobs.iter().filter(|j| j.status == Status::Queued).map(|j| j.id).collect();
            for id in waiting {
                inner.queue.finish(id, Status::Cancelled, None);
            }
            for (_, control) in inner.current.iter().chain(&inner.looking_up) {
                control.cancel();
            }
        }
        for _ in 0..100 {
            if state.lock().current.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let leftovers = state.lock().leftovers();
        leftovers.iter().for_each(|dir| download::remove_temp(dir));
        app.exit(0);
        Ok(())
    })
    .await
}
