//! Run yt-dlp once, passing on what it prints, with a way to cancel it.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Mutex;

use crate::job::JobObject;
use crate::tools::command;

/// Unfinished files live in this folder inside the target folder. Being on
/// the same drive, finished files move into place instantly.
pub const TEMP_DIR: &str = ".sciob-tmp";

/// Shared between the download thread and the Cancel button.
#[derive(Default)]
pub struct Control {
    cancelled: AtomicBool,
    job: Mutex<Option<JobObject>>,
}

impl Control {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Stop yt-dlp and everything it started.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(job) = self.job.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            job.terminate();
        }
    }

    fn set_job(&self, job: Option<JobObject>) {
        *self.job.lock().unwrap_or_else(|p| p.into_inner()) = job;
        if self.is_cancelled() {
            self.cancel(); // cancelled while starting
        }
    }
}

/// Send each line of a pipe on, until the pipe closes.
fn forward_lines(pipe: impl Read + Send + 'static, tx: Sender<String>) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        let mut buf = Vec::new();
        // Read bytes, not text: a program yt-dlp runs may print something
        // that isn't UTF-8, and that mustn't end the loop.
        while matches!(reader.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
            let text = String::from_utf8_lossy(&buf);
            // FFmpeg redraws its status with \r: only the last state matters.
            let line = text.trim_end_matches(['\r', '\n']).rsplit('\r').next().unwrap_or("").to_string();
            buf.clear();
            if tx.send(line).is_err() {
                break;
            }
        }
    });
}

/// Run yt-dlp to the end and return its exit code (-1 if it was stopped).
pub fn run(exe: &Path, args: &[String], control: &Control, on_line: &mut dyn FnMut(&str)) -> Result<i32, String> {
    let mut child = command(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("yt-dlp couldn't be started: {e}"))?;
    match JobObject::containing(&child) {
        Ok(job) => control.set_job(Some(job)),
        Err(e) => {
            // Without the job, Cancel couldn't stop the download: don't start it.
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("Windows couldn't supervise yt-dlp: {e}"));
        }
    }

    let (tx, rx) = mpsc::channel();
    if let Some(pipe) = child.stdout.take() {
        forward_lines(pipe, tx.clone());
    }
    if let Some(pipe) = child.stderr.take() {
        forward_lines(pipe, tx.clone());
    }
    drop(tx); // only the reader threads hold senders now, so the loop below ends with them
    for line in rx {
        if !line.trim().is_empty() {
            on_line(&line);
        }
    }
    let status = child.wait();
    control.set_job(None); // closes the job, ending anything left in it
    Ok(status.ok().and_then(|s| s.code()).unwrap_or(-1))
}

pub fn temp_dir(target: &str, name: &str) -> PathBuf {
    Path::new(target).join(TEMP_DIR).join(name)
}

/// Delete a download's unfinished files, and the folder around them if no
/// other download is using it.
pub fn remove_temp(dir: &Path) {
    // Just-stopped processes can hold their files for a moment longer.
    for _ in 0..20 {
        if !dir.exists() || std::fs::remove_dir_all(dir).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if let Some(parent) = dir.parent().filter(|p| p.file_name().is_some_and(|n| n == TEMP_DIR)) {
        let _ = std::fs::remove_dir(parent); // fails unless it's empty, as intended
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::system_exe;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn passes_on_both_streams_and_the_exit_code() {
        let mut lines = Vec::new();
        let args = strings(&["/c", "echo out& echo err 1>&2& exit 4"]);
        let code = run(&system_exe("cmd.exe"), &args, &Control::default(), &mut |l| lines.push(l.trim().to_string()));
        lines.sort();
        assert_eq!((code, lines), (Ok(4), strings(&["err", "out"])));
        assert!(run(Path::new("no-such.exe"), &[], &Control::default(), &mut |_| {}).is_err());
    }

    #[test]
    fn cancel_stops_child_processes_too() {
        // cmd starts ping, like yt-dlp.exe starts its worker. If only cmd
        // were killed, ping would hold the pipe open for a minute.
        let control = Arc::new(Control::default());
        let canceller = control.clone();
        let started = Instant::now();
        let args = strings(&["/c", "ping -n 60 127.0.0.1"]);
        let mut first = true;
        run(&system_exe("cmd.exe"), &args, &control, &mut |_| {
            if std::mem::take(&mut first) {
                canceller.cancel();
            }
        })
        .unwrap();
        assert!(control.is_cancelled());
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn temp_folder_goes_only_when_unused() {
        let target = tempfile::tempdir().unwrap();
        let t = target.path().to_str().unwrap();
        let (a, b) = (temp_dir(t, "a"), temp_dir(t, "b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("x.part"), "x").unwrap();
        remove_temp(&a);
        assert!(!a.exists() && b.exists());
        remove_temp(&b);
        assert!(!target.path().join(TEMP_DIR).exists() && target.path().exists());
    }
}
