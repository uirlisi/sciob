//! The app's own copy of yt-dlp.exe: download it, check it, keep it current.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::tools::{run, system_exe};

const LATEST: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest";
const EXE: &str = "yt-dlp.exe";
const SUMS: &str = "SHA2-256SUMS";

pub fn exe_path(data_dir: &Path) -> PathBuf {
    data_dir.join("bin").join(EXE)
}

/// The installed version, or None if it isn't there or doesn't run.
pub fn version(exe: &Path) -> Option<String> {
    if !exe.is_file() {
        return None;
    }
    // Generous: on first run, antivirus software scans the file.
    let out = run(exe, &["--ignore-config", "--version"], Duration::from_secs(60));
    let version = out.stdout.trim();
    (out.code == 0 && !version.is_empty()).then(|| version.to_string())
}

/// The newest stable version, read from where GitHub's "latest release" link
/// leads. None when offline.
pub fn latest_version() -> Option<String> {
    let args = ["-sI", "--max-time", "8", "-o", "NUL", "-w", "%{redirect_url}", LATEST];
    let out = run(system_exe("curl.exe"), &args, Duration::from_secs(12));
    let tag = out.stdout.trim().rsplit_once("/tag/")?.1.to_string();
    (!numbers(&tag).is_empty()).then_some(tag)
}

fn numbers(version: &str) -> Vec<u64> {
    version.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect()
}

/// Versions are dates, "2026.12.12"; nightlies add a time, "2026.12.15.232815".
pub fn is_older(version: &str, than: &str) -> bool {
    numbers(version) < numbers(than)
}

fn curl_download(url: &str, to: &Path) -> Result<(), String> {
    let to = to.to_string_lossy();
    let args = [
        "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--retry", "2", "--connect-timeout", "15", "-o", &to, url,
    ];
    let out = run(system_exe("curl.exe"), &args, Duration::from_secs(600));
    if out.code == 0 {
        Ok(())
    } else {
        Err(format!("The download from GitHub failed. Check your internet connection and try again.\n{}", out.tail()))
    }
}

fn sha256(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The checksum listed for `name` in a SHA2-256SUMS file ("<hash>  <name>").
fn listed_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

/// Download yt-dlp.exe from its official release. It only gets its real name
/// once its checksum matches the one published with it.
pub fn install(data_dir: &Path) -> Result<String, String> {
    let exe = exe_path(data_dir);
    let dir = exe.parent().expect("exe_path has a folder");
    std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    let partial = dir.join("yt-dlp.exe.partial");
    let sums = dir.join(SUMS);

    let result = (|| {
        // Ask for one specific release, so both files are from the same one
        // even if a new version comes out in between.
        let tag = latest_version().ok_or("GitHub couldn't be reached. Check your internet connection and try again.")?;
        let base = format!("https://github.com/yt-dlp/yt-dlp/releases/download/{tag}");
        curl_download(&format!("{base}/{SUMS}"), &sums)?;
        curl_download(&format!("{base}/{EXE}"), &partial)?;
        let text = std::fs::read_to_string(&sums).map_err(|e| e.to_string())?;
        let wanted = listed_sum(&text, EXE).ok_or("The release's checksum list doesn't mention yt-dlp.exe.")?;
        if sha256(&partial).map_err(|e| e.to_string())? != wanted {
            return Err("The downloaded yt-dlp.exe doesn't match its published checksum, so it was deleted. Try again.".into());
        }
        std::fs::rename(&partial, &exe).map_err(|e| format!("Couldn't put yt-dlp.exe in place: {e}"))?;
        version(&exe).ok_or_else(|| {
            "yt-dlp.exe was downloaded but doesn't start. Antivirus software may be blocking it.".to_string()
        })
    })();
    let _ = std::fs::remove_file(&partial);
    let _ = std::fs::remove_file(&sums);
    result
}

/// Let yt-dlp update itself ("stable" or "nightly"); it checks its own
/// downloads. Returns the version afterwards.
pub fn update(exe: &Path, nightly: bool) -> Result<String, String> {
    let channel = if nightly { "nightly" } else { "stable" };
    let out = run(exe, &["--ignore-config", "--update-to", channel], Duration::from_secs(600));
    if out.code != 0 {
        return Err(format!("yt-dlp couldn't update itself.\n{}", out.tail()));
    }
    let version = version(exe).ok_or("yt-dlp doesn't start after the update. Choose “Get yt-dlp” to install it again.")?;
    let _ = std::fs::remove_file(exe.with_extension("exe.old")); // the previous version, left by the update
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_older("2026.11.23", "2026.12.12"));
        assert!(!is_older("2026.12.12", "2026.12.12"));
        assert!(!is_older("2026.12.15.232815", "2026.12.12"));
        assert!(is_older("2026.12.12", "2026.12.12.1"));
    }

    #[test]
    fn checksums() {
        let h = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let sums = format!("{}  yt-dlp\n{}  yt-dlp.exe\n{}  yt-dlp_x86.exe\n", "0".repeat(64), h, "1".repeat(64));
        assert_eq!(listed_sum(&sums, "yt-dlp.exe").as_deref(), Some(h));
        assert_eq!(listed_sum(&sums, "other.exe"), None);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("f"), "abc").unwrap();
        assert_eq!(sha256(&dir.path().join("f")).unwrap(), h);
    }
}
