//! Read a cookies.txt (Netscape format): is it signed in, when does it
//! expire, and a filtered temporary copy for yt-dlp.
//!
//! These files are live logins. Their contents never go to the page, to a log
//! or into an error message; only names of missing cookies and dates do.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::links::{in_domain, Site};

const WARN_DAYS: i64 = 14;
const DAY: i64 = 86_400;
const HEADER: &str = "# Netscape HTTP Cookie File";

impl Site {
    /// The sites Sciob can use a login for. The others show their videos
    /// without one.
    pub const WITH_COOKIES: [Site; 3] = [Site::YouTube, Site::Facebook, Site::X];

    /// Cookies that exist only when signed in.
    fn login_cookies(self) -> &'static [&'static str] {
        match self {
            Site::YouTube => &["LOGIN_INFO", "SAPISID", "__Secure-3PSID"],
            Site::Facebook => &["c_user", "xs"],
            Site::X => &["auth_token", "ct0"],
            Site::Rumble | Site::BitChute | Site::Odysee | Site::Other => &[],
        }
    }

    /// The domain that must hold them.
    fn login_domain(self) -> &'static str {
        match self {
            Site::YouTube => "youtube.com",
            Site::Facebook => "facebook.com",
            Site::X => "x.com",
            Site::Rumble => "rumble.com",
            Site::BitChute => "bitchute.com",
            Site::Odysee => "odysee.com",
            Site::Other => "",
        }
    }

    /// Domains whose cookies yt-dlp gets for this site.
    fn cookie_domains(self) -> &'static [&'static str] {
        match self {
            Site::YouTube => &["youtube.com", "google.com"],
            Site::Facebook => &["facebook.com"],
            Site::X => &["x.com", "twitter.com"],
            Site::Rumble | Site::BitChute | Site::Odysee | Site::Other => &[],
        }
    }
}

struct Cookie<'a> {
    /// Lower case, without the leading dot.
    domain: String,
    name: &'a str,
    /// Unix time; 0 = until the browser closes.
    expires: i64,
}

/// One line of the file; None for comments, blanks and anything malformed.
fn parse_line(line: &str) -> Option<Cookie<'_>> {
    let line = line.trim_end_matches(['\r', '\n']);
    let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
    if line.starts_with('#') {
        return None;
    }
    let parts: Vec<&str> = line.split('\t').collect();
    if parts.len() != 7 {
        return None;
    }
    Some(Cookie {
        domain: parts[0].trim_start_matches('.').to_ascii_lowercase(),
        name: parts[5],
        expires: parts[4].trim().parse().unwrap_or(0),
    })
}

/// What the Setup page shows for a cookies file.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CookieStatus {
    /// "none", "ok", "warning" or "error".
    pub level: &'static str,
    pub message: String,
}

impl CookieStatus {
    fn new(level: &'static str, message: impl Into<String>) -> Self {
        CookieStatus { level, message: message.into() }
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn check(path: &str, site: Site) -> CookieStatus {
    if path.is_empty() {
        return CookieStatus::new("none", "No file chosen. Only needed for videos that require signing in.");
    }
    match std::fs::read(path) {
        Ok(bytes) => check_text(&String::from_utf8_lossy(&bytes), site, now()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => CookieStatus::new("error", "The file is no longer there."),
        Err(_) => CookieStatus::new("error", "The file can't be read."),
    }
}

fn check_text(text: &str, site: Site, now: i64) -> CookieStatus {
    let name = site.name();
    let all: Vec<Cookie> = text.lines().filter_map(parse_line).collect();
    let has_site = |s: Site| all.iter().any(|c| in_domain(&c.domain, s.login_domain()));
    if !has_site(site) {
        return CookieStatus::new(
            "error",
            match Site::ALL.into_iter().find(|s| has_site(*s)) {
                Some(other) => format!("This file has {} cookies, not {name} ones.", other.name()),
                None => format!("No {name} cookies in this file. Is it a cookies.txt export?"),
            },
        );
    }

    let expiry = |wanted: &str| {
        all.iter().rev().find(|c| c.name == wanted && in_domain(&c.domain, site.login_domain())).map(|c| c.expires)
    };
    let missing: Vec<&str> = site.login_cookies().iter().copied().filter(|n| expiry(n).is_none()).collect();
    if missing.len() == site.login_cookies().len() {
        return CookieStatus::new("error", format!("Not signed in: the file has no {name} login cookies."));
    }
    let soonest = site.login_cookies().iter().filter_map(|n| expiry(n)).filter(|e| *e > 0).min();
    if soonest.is_some_and(|e| e < now) {
        return CookieStatus::new("error", format!("The {name} login in this file has expired. Export it again."));
    }
    if !missing.is_empty() {
        let missing = missing.join(", ");
        return CookieStatus::new(
            "warning",
            format!("Some login cookies are missing ({missing}). Export it again if downloads fail."),
        );
    }
    match soonest {
        Some(e) if e < now + WARN_DAYS * DAY => {
            let when = match (e - now) / DAY {
                0 => "today".into(),
                1 => "tomorrow".into(),
                d => format!("in {d} days"),
            };
            CookieStatus::new("warning", format!("Signed in, but the login expires {when}."))
        }
        Some(e) => CookieStatus::new("ok", format!("Signed in, valid until {}. {name} can end it sooner.", date(e))),
        None => CookieStatus::new("ok", format!("Signed in. {name} can end the login at any time.")),
    }
}

/// Unix time as "2027-11-26" (UTC), by the usual civil-from-days arithmetic.
fn date(unix: i64) -> String {
    let z = unix.div_euclid(DAY) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Only this site's cookies, with the header line yt-dlp insists on.
fn filtered(text: &str, site: Site) -> String {
    let mut out = format!("{HEADER}\n");
    for line in text.lines() {
        if parse_line(line).is_some_and(|c| site.cookie_domains().iter().any(|d| in_domain(&c.domain, d))) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// A temporary cookies file, deleted when this value goes out of scope
/// (Rust runs `drop` then, also on an early return).
pub struct TempCookies(pub PathBuf);

impl TempCookies {
    /// yt-dlp writes back to the file it is given, so it gets this copy and
    /// the user's own file is never changed.
    pub fn create(source: &str, site: Site, dir: &Path, name: &str) -> std::io::Result<TempCookies> {
        let bytes = std::fs::read(source)?;
        std::fs::create_dir_all(dir)?;
        let temp = TempCookies(dir.join(format!("cookies-{name}.txt")));
        std::fs::write(&temp.0, filtered(&String::from_utf8_lossy(&bytes), site))?;
        Ok(temp)
    }
}

impl Drop for TempCookies {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_797_000_000;

    fn line(domain: &str, name: &str, expires: i64) -> String {
        format!("{domain}\tTRUE\t/\tTRUE\t{expires}\t{name}\tSECRET\n")
    }

    fn youtube(expires: i64) -> String {
        format!("{HEADER}\n\n#HttpOnly_")
            + &line(".youtube.com", "LOGIN_INFO", expires)
            + &line(".youtube.com", "SAPISID", expires + 5 * i64::from(expires > 0))
            + &line(".youtube.com", "__Secure-3PSID", expires + 9 * i64::from(expires > 0))
    }

    #[test]
    fn youtube_states() {
        let level = |text: &str| check_text(text, Site::YouTube, NOW).level;
        let far = check_text(&youtube(NOW + 100 * DAY), Site::YouTube, NOW);
        assert_eq!(far.level, "ok");
        assert!(far.message.contains(&date(NOW + 100 * DAY)), "{}", far.message);
        assert_eq!(level(&youtube(NOW + 3 * DAY)), "warning");
        assert_eq!(level(&youtube(NOW - 1)), "error");
        assert_eq!(level(&youtube(0)), "ok", "session cookies have no date");
        assert_eq!(level(&line(".youtube.com", "PREF", 0)), "error");
        assert_eq!(level(&line(".youtube.com", "SAPISID", NOW + 100 * DAY)), "warning");
        assert_eq!(level("garbage\n\n"), "error");
        assert_eq!(level(""), "error");
        // login cookies of a look-alike domain don't count
        assert_eq!(level(&line(".notyoutube.com", "SAPISID", NOW + 100 * DAY)), "error");
    }

    #[test]
    fn facebook_and_the_wrong_site() {
        let fb = line(".facebook.com", "c_user", NOW + 100 * DAY) + &line(".facebook.com", "xs", NOW + 100 * DAY);
        assert_eq!(check_text(&fb, Site::Facebook, NOW).level, "ok");
        assert!(check_text(&fb, Site::YouTube, NOW).message.contains("Facebook cookies, not YouTube"));
    }

    #[test]
    fn x_states() {
        let signed_in = line(".x.com", "auth_token", NOW + 100 * DAY) + &line(".x.com", "ct0", NOW + 100 * DAY);
        assert_eq!(check_text(&signed_in, Site::X, NOW).level, "ok");
        assert_eq!(check_text(&line(".x.com", "guest_id", 0), Site::X, NOW).level, "error", "not signed in");
        assert_eq!(check_text(&line(".netflix.com", "auth_token", 0), Site::X, NOW).level, "error");
        assert!(filtered(&(signed_in + &line(".facebook.com", "xs", 0)), Site::X).lines().count() == 3);
    }

    #[test]
    fn messages_never_contain_values() {
        for text in [youtube(NOW - 1), youtube(NOW + DAY), line(".youtube.com", "SAPISID", 0)] {
            assert!(!check_text(&text, Site::YouTube, NOW).message.contains("SECRET"));
        }
    }

    #[test]
    fn missing_file_and_none() {
        assert_eq!(check("", Site::YouTube).level, "none");
        assert_eq!(check(r"C:\no\such\file.txt", Site::YouTube).level, "error");
    }

    #[test]
    fn temp_copy_is_filtered_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("mine.txt");
        let text = youtube(NOW).replace('\n', "\r\n")
            + &line(".google.com", "SID", 0)
            + &line(".facebook.com", "xs", 0)
            + &line("bank.example", "session", 0);
        std::fs::write(&source, &text).unwrap();
        let path = {
            let temp =
                TempCookies::create(source.to_str().unwrap(), Site::YouTube, &dir.path().join("tmp"), "1").unwrap();
            let copy = std::fs::read_to_string(&temp.0).unwrap();
            assert!(copy.starts_with(HEADER));
            assert_eq!(copy.lines().count(), 5);
            assert!(copy.contains("#HttpOnly_.youtube.com") && copy.contains(".google.com"));
            assert!(!copy.contains("facebook") && !copy.contains("bank") && !copy.contains('\r'));
            temp.0.clone()
        };
        assert!(!path.exists());
        assert_eq!(std::fs::read_to_string(&source).unwrap(), text);
    }

    #[test]
    fn dates() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_709_164_800), "2024-02-29");
        assert_eq!(date(1_798_761_599), "2026-12-31");
    }
}
