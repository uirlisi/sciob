//! Run other programs without a console window, and find Deno and FFmpeg.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Without this flag every yt-dlp call would flash a console window, because
/// the app itself has none.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A `Command` that never shows a console window.
pub fn command(exe: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// What a finished program printed.
pub struct RunOutput {
    /// -1 when the program couldn't be started or ran out of time.
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl RunOutput {
    /// The last few lines of whatever it said, for an error message.
    pub fn tail(&self) -> String {
        let text = if self.stderr.trim().is_empty() { &self.stdout } else { &self.stderr };
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        lines[lines.len().saturating_sub(6)..].join("\n")
    }
}

/// Read a whole pipe on its own thread.
fn read_all(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    })
}

/// Run a program to the end and capture its output. Problems come back in the
/// result (code -1) rather than as an error.
pub fn run(exe: impl AsRef<std::ffi::OsStr>, args: &[&str], timeout: Duration) -> RunOutput {
    let spawned =
        command(exe).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => return RunOutput { code: -1, stdout: String::new(), stderr: e.to_string() },
    };

    // Read both pipes at once: a program that fills one pipe while we wait on
    // the other would otherwise hang. `take()` moves each pipe out of `child`,
    // so the threads own them.
    let out = read_all(child.stdout.take());
    let err = read_all(child.stderr.take());

    let started = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(-1),
            Ok(None) if started.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return RunOutput { code: -1, stdout: String::new(), stderr: "It took too long and was stopped.".into() };
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => break -1,
        }
    };
    RunOutput { code, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() }
}

/// A program that ships with Windows, by full path (so a same-named file
/// elsewhere on PATH can't take its place).
pub fn system_exe(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    Path::new(&root).join("System32").join(name)
}

/// Folders to search: PATH first, then where winget, Deno's own installer and
/// Chocolatey put things. Those matter right after an install, when this
/// process still has the old PATH.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    for (var, rest) in [
        ("LOCALAPPDATA", r"Microsoft\WinGet\Links"),
        ("USERPROFILE", r".deno\bin"),
        ("ProgramData", r"chocolatey\bin"),
    ] {
        if let Some(base) = std::env::var_os(var) {
            dirs.push(Path::new(&base).join(rest));
        }
    }
    dirs
}

fn find_in(name: &str, beside: Option<&str>, dirs: &[PathBuf]) -> Option<PathBuf> {
    // Relative PATH entries would depend on the current folder: skip them.
    dirs.iter()
        .filter(|d| d.is_absolute() && beside.is_none_or(|b| d.join(b).is_file()))
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

pub fn find_deno() -> Option<PathBuf> {
    find_in("deno.exe", None, &search_dirs())
}

/// FFmpeg counts only with ffprobe beside it: yt-dlp looks for both in the
/// one folder it is given.
pub fn find_ffmpeg() -> Option<PathBuf> {
    find_in("ffmpeg.exe", Some("ffprobe.exe"), &search_dirs())
}

/// "2.9.8" out of "deno 2.9.8 (stable…)", "9.0.2-essentials…" out of
/// "ffmpeg version 9.0.2-essentials…".
pub fn version_of(exe: &Path, flag: &str) -> Option<String> {
    let out = run(exe, &[flag], Duration::from_secs(15));
    let line = out.stdout.lines().next()?;
    line.split_whitespace().find(|w| w.starts_with(|c: char| c.is_ascii_digit())).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_exe_in_order_and_skips_relative_dirs() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let dirs = vec![PathBuf::from("."), a.path().to_path_buf(), b.path().to_path_buf()];
        std::fs::write(b.path().join("ffmpeg.exe"), "").unwrap();
        assert_eq!(find_in("ffmpeg.exe", None, &dirs), Some(b.path().join("ffmpeg.exe")));
        assert_eq!(find_in("ffmpeg.exe", Some("ffprobe.exe"), &dirs), None);
        std::fs::write(b.path().join("ffprobe.exe"), "").unwrap();
        std::fs::write(a.path().join("ffmpeg.exe"), "").unwrap();
        assert_eq!(find_in("ffmpeg.exe", None, &dirs), Some(a.path().join("ffmpeg.exe")));
        assert_eq!(find_in("ffmpeg.exe", Some("ffprobe.exe"), &dirs), Some(b.path().join("ffmpeg.exe")));
    }

    #[test]
    fn run_reports_exit_code_missing_program_and_timeout() {
        let cmd = system_exe("cmd.exe");
        let r = run(&cmd, &["/c", "echo hi& exit 3"], Duration::from_secs(10));
        assert_eq!((r.code, r.stdout.trim()), (3, "hi"));
        assert_eq!(run("no-such-program-xyz", &[], Duration::from_secs(1)).code, -1);
        let r = run(system_exe("ping.exe"), &["-n", "20", "127.0.0.1"], Duration::from_millis(200));
        assert_eq!(r.code, -1);
        assert!(r.stderr.contains("too long"));
    }
}
