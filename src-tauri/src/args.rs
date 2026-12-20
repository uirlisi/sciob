//! Turn a link and the ticked options into yt-dlp arguments.

use std::path::Path;

use crate::links::{Link, Site};
use crate::settings::Options;

/// yt-dlp never sees a title as a file name: files are called "sciob-<id>"
/// until `finish.rs` gives them their real name.
pub const FILE_PREFIX: &str = "sciob-";

/// The lines yt-dlp prints for us start with these; see `progress.rs`.
pub const TAG_INFO: &str = "[sciob:info] ";
pub const TAG_DOWNLOAD: &str = "[sciob:dl] ";
pub const TAG_POSTPROCESS: &str = "[sciob:pp] ";
pub const TAG_FILE: &str = "[sciob:file] ";

/// Where things are for one download.
pub struct Places<'a> {
    /// Finished files, until they get their name and move to the target.
    pub done: &'a Path,
    /// Unfinished files go here until they're complete.
    pub temp: &'a Path,
    /// A list of videos to skip, in yt-dlp's "download archive" format.
    pub archive: Option<&'a Path>,
    pub cookies: Option<&'a Path>,
    pub deno: Option<&'a Path>,
    pub ffmpeg: Option<&'a Path>,
}

/// Split a typed command line into arguments. Double quotes group words;
/// backslashes are ordinary characters, as Windows paths need.
pub fn split_extra(text: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current: Option<String> = None;
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                current.get_or_insert_default();
            }
            c if c.is_whitespace() && !quoted => args.extend(current.take()),
            c => current.get_or_insert_default().push(c),
        }
    }
    if quoted {
        return Err("The extra yt-dlp options have an unclosed quote (\").".into());
    }
    args.extend(current);
    Ok(args)
}

/// Language codes for --sub-langs. A plain code should also find regional
/// subtitles: "en" -> "en,en-.*" (en-GB, en-US).
///
/// Not so with automatic subtitles: there, "en-ja" is a machine translation
/// from Japanese, and YouTube soon answers "too many requests" to those.
/// (yt-dlp ignores case, so a pattern can't tell en-JA from en-ja.)
fn sub_langs(text: &str, auto: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    for code in text.split([',', ' ', ';']).filter(|c| !c.is_empty()) {
        out.push(code.to_string());
        let plain = (2..=3).contains(&code.len()) && code != "all" && code.chars().all(|c| c.is_ascii_alphabetic());
        if plain && !auto {
            out.push(format!("{code}-.*"));
        } else if plain && code.eq_ignore_ascii_case("en") {
            out.extend(["en-US".into(), "en-GB".into()]);
        }
    }
    if out.is_empty() {
        return sub_langs("en", auto);
    }
    out.join(",")
}

/// yt-dlp mentions it when it skips a video: see diagnose.rs.
const NOT_LIVE: &str = "!is_live";

/// Rumble refuses yt-dlp's own way of connecting (403), but not a browser's.
/// yt-dlp.exe can connect like one.
fn connect_as(site: Site) -> &'static [&'static str] {
    if site == Site::Rumble { &["--impersonate", "chrome"] } else { &[] }
}

pub fn build(link: &Link, o: &Options, places: &Places) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = Vec::new();
    let mut add = |items: &[&str]| args.extend(items.iter().map(|s| s.to_string()));
    let path = |p: &Path| p.to_string_lossy().into_owned();

    // Predictable output, whatever yt-dlp configuration the PC has.
    add(&["--ignore-config", "--encoding", "utf-8", "--color", "never", "--newline"]);
    // --print would otherwise mean "quiet, and don't download".
    add(&["--no-quiet", "--progress", "--no-simulate"]);
    add(connect_as(link.site));
    let progress = "%(progress.{status,downloaded_bytes,total_bytes,total_bytes_estimate,speed,eta})j";
    let template = format!("{{\"p\":{progress},\"v\":%(info.vcodec)j,\"a\":%(info.acodec)j}}");
    add(&["--progress-template", &format!("download:{TAG_DOWNLOAD}{template}")]);
    add(&["--progress-template", &format!("postprocess:{TAG_POSTPROCESS}%(progress.{{status,postprocessor}})j")]);
    add(&["--print", &format!("before_dl:{TAG_INFO}%(.{{id,title,extractor_key,filename,playlist_index,n_entries,playlist_count}})j")]);
    add(&["--print", &format!("after_move:{TAG_FILE}%(filepath)j")]);

    add(&["-P", &format!("home:{}", path(places.done)), "-P", &format!("temp:{}", path(places.temp))]);
    add(&["-o", &format!("{FILE_PREFIX}%(id).100s.%(ext)s"), "--windows-filenames"]);
    if let Some(archive) = places.archive {
        add(&["--download-archive", &path(archive)]);
    }
    if let Some(deno) = places.deno {
        add(&["--js-runtimes", &format!("deno:{}", path(deno))]);
    }
    if let Some(dir) = places.ffmpeg.and_then(Path::parent) {
        add(&["--ffmpeg-location", &path(dir)]);
    }
    if let Some(cookies) = places.cookies {
        add(&["--cookies", &path(cookies)]);
    }

    let res = if o.max_height > 0 { format!("res:{}", o.max_height) } else { "res".into() };
    let audio_only = matches!(o.format.as_str(), "mp3" | "m4a");
    match o.format.as_str() {
        "mp3" => add(&["-f", "ba/b", "-x", "--audio-format", "mp3", "--audio-quality", "0"]),
        "m4a" => add(&["-f", "ba[acodec^=mp4a]/ba/b", "-x", "--audio-format", "m4a"]),
        "mkv" => add(&["-S", &res, "--merge-output-format", "mkv", "--remux-video", "mkv"]),
        // Size first, then the codecs every player handles. YouTube has H.264
        // up to 1080p only, so larger sizes come as VP9 or AV1.
        _ => {
            add(&["-S", &format!("{res},fps,vcodec:h264,acodec:aac")]);
            add(&["--merge-output-format", "mp4", "--remux-video", "mp4"]);
        }
    }
    if o.subtitles && !audio_only {
        add(&["--write-subs", "--embed-subs", "--sub-langs", &sub_langs(&o.sub_langs, o.auto_subs)]);
        // Don't leave the separate subtitle files behind once embedded.
        add(&["--compat-options", "no-keep-subs"]);
        // A refused subtitle becomes a warning and the video still downloads.
        // Real errors still give a failure exit code.
        add(&["--ignore-errors"]);
        if o.auto_subs {
            add(&["--write-auto-subs"]);
        }
    }
    if o.embed_thumbnail {
        add(&["--embed-thumbnail", "--convert-thumbnails", "jpg"]);
    }
    if o.embed_metadata {
        add(&["--embed-metadata"]);
    }
    add(&[if o.embed_chapters { "--embed-chapters" } else { "--no-embed-chapters" }]);
    add(&[if o.playlist { "--yes-playlist" } else { "--no-playlist" }]);
    if link.site == Site::Other {
        // Sciob can't see from the link whether it leads to a whole channel,
        // and --no-playlist doesn't limit those.
        if !o.playlist {
            add(&["--playlist-items", "1"]);
        }
        // A live stream has no set end: the queue would wait for it forever.
        add(&["--match-filters", NOT_LIVE]);
    }
    if o.remove_sponsors && link.site == Site::YouTube {
        add(&["--sponsorblock-remove", "sponsor"]);
    }
    if o.overwrite {
        add(&["--force-overwrites"]);
    }

    // Last, so they win over the options above.
    args.extend(split_extra(&o.extra)?);
    // Everything after "--" is a link, never an option.
    args.push("--".into());
    args.push(link.url.clone());
    Ok(args)
}

/// Arguments for asking yt-dlp only for a video's title. It skips what's
/// needed only for downloading.
pub fn title(link: &Link, o: &Options, cookies: Option<&Path>) -> Result<Vec<String>, String> {
    let mut args = vec!["--ignore-config".to_string()];
    args.extend(connect_as(link.site).iter().map(|s| s.to_string()));
    // First, so they can't change what is printed. They may hold a proxy.
    args.extend(split_extra(&o.extra)?);
    let print = format!("{TAG_INFO}%(.{{id,title}})j");
    args.extend(
        [
            "--encoding", "utf-8", "--color", "never", "--simulate", "--no-playlist", "--playlist-items", "1",
            "--ignore-no-formats-error", "--no-js-runtimes", "--socket-timeout", "15", "--print", &print,
        ]
        .map(String::from),
    );
    if let Some(cookies) = cookies {
        args.extend(["--cookies".into(), cookies.to_string_lossy().into_owned()]);
    }
    args.extend(["--".into(), link.url.clone()]);
    Ok(args)
}

/// Arguments for asking YouTube's title service with curl.
pub fn youtube_title(url: &str) -> Vec<String> {
    let url = format!("url={url}"); // curl encodes what follows the "="
    [
        "-fsS", "--proto", "=https", "--max-time", "8", "-G", "--data-urlencode", &url, "-d", "format=json",
        "https://www.youtube.com/oembed",
    ]
    .map(String::from)
    .to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(site: Site, change: impl Fn(&mut Options)) -> Vec<String> {
        let mut o = Options::default();
        change(&mut o);
        let link = Link { url: "https://youtu.be/a".into(), site };
        let places = Places {
            done: Path::new(r"D:\Físeáin\.sciob-tmp\1\done"),
            temp: Path::new(r"D:\Físeáin\.sciob-tmp\1\parts"),
            archive: None,
            cookies: None,
            deno: Some(Path::new(r"C:\t\deno.exe")),
            ffmpeg: Some(Path::new(r"C:\f f\ffmpeg.exe")),
        };
        build(&link, &o, &places).unwrap()
    }

    /// True if the arguments contain these, next to each other.
    fn has(args: &[String], want: &[&str]) -> bool {
        args.windows(want.len()).any(|w| w == want)
    }

    #[test]
    fn places_and_link() {
        let a = args(Site::YouTube, |_| {});
        assert_eq!(a[0], "--ignore-config");
        assert_eq!(a[a.len() - 2..], ["--", "https://youtu.be/a"]);
        assert!(has(&a, &["-P", r"home:D:\Físeáin\.sciob-tmp\1\done", "-P", r"temp:D:\Físeáin\.sciob-tmp\1\parts"]));
        assert!(has(&a, &["--js-runtimes", r"deno:C:\t\deno.exe", "--ffmpeg-location", r"C:\f f"]));
        assert!(!has(&a, &["--cookies"]) && !has(&a, &["--download-archive"]));
    }

    #[test]
    fn asking_for_a_title() {
        let link = Link { url: "https://fb.watch/a".into(), site: Site::Facebook };
        let o = Options { extra: "--proxy socks5://x --no-simulate".into(), ..Default::default() };
        let a = title(&link, &o, Some(Path::new("c.txt"))).unwrap();
        assert!(has(&a, &["--proxy", "socks5://x"]) && has(&a, &["--cookies", "c.txt", "--", "https://fb.watch/a"]));
        let at = |x: &str| a.iter().position(|y| y == x).unwrap();
        assert!(at("--simulate") > at("--no-simulate"), "a lookup never downloads");
        assert!(youtube_title("https://youtu.be/a&b").contains(&"url=https://youtu.be/a&b".to_string()));
    }

    #[test]
    fn only_rumble_needs_a_browsers_connection() {
        let flag = ["--impersonate", "chrome"];
        for site in Site::ALL {
            assert_eq!(has(&args(site, |_| {}), &flag), site == Site::Rumble);
        }
        let link = Link { url: "https://rumble.com/v1".into(), site: Site::Rumble };
        assert!(has(&title(&link, &Options::default(), None).unwrap(), &flag));
    }

    #[test]
    fn other_sites_are_kept_in_check() {
        let one = ["--playlist-items", "1"];
        let live = ["--match-filters", NOT_LIVE];
        let a = args(Site::Other, |_| {});
        assert!(has(&a, &one) && has(&a, &live));
        let a = args(Site::Other, |o| o.playlist = true);
        assert!(!has(&a, &one) && has(&a, &live));
        let a = args(Site::YouTube, |_| {});
        assert!(!has(&a, &one) && !has(&a, &live));
    }

    #[test]
    fn formats() {
        let f = |format: &str, h: u32| {
            args(Site::YouTube, |o| {
                o.format = format.into();
                o.max_height = h;
            })
        };
        assert!(has(&f("mp4", 720), &["-S", "res:720,fps,vcodec:h264,acodec:aac", "--merge-output-format", "mp4"]));
        assert!(has(&f("mp4", 0), &["-S", "res,fps,vcodec:h264,acodec:aac"]));
        assert!(has(&f("mkv", 0), &["-S", "res", "--merge-output-format", "mkv"]));
        assert!(has(&f("mp3", 720), &["-x", "--audio-format", "mp3"]));
        assert!(!has(&f("mp3", 720), &["-S"]));
        assert!(has(&f("m4a", 0), &["--audio-format", "m4a"]));
    }

    #[test]
    fn each_checkbox() {
        let on = |flag: &str, change: fn(&mut Options)| {
            assert!(!has(&args(Site::YouTube, |_| {}), &[flag]), "{flag} is off by default");
            assert!(has(&args(Site::YouTube, change), &[flag]), "{flag}");
        };
        on("--embed-subs", |o| o.subtitles = true);
        on("--ignore-errors", |o| o.subtitles = true);
        on("--write-auto-subs", |o| {
            o.subtitles = true;
            o.auto_subs = true;
        });
        on("--embed-thumbnail", |o| o.embed_thumbnail = true);
        on("--no-embed-chapters", |o| o.embed_chapters = false);
        on("--yes-playlist", |o| o.playlist = true);
        on("--sponsorblock-remove", |o| o.remove_sponsors = true);
        on("--force-overwrites", |o| o.overwrite = true);
        assert!(!has(&args(Site::YouTube, |o| o.embed_metadata = false), &["--embed-metadata"]));
        assert!(!has(&args(Site::Facebook, |o| o.remove_sponsors = true), &["--sponsorblock-remove"]));
        let audio = args(Site::YouTube, |o| {
            o.subtitles = true;
            o.format = "mp3".into();
        });
        assert!(!has(&audio, &["--embed-subs"]));
    }

    #[test]
    fn subtitle_languages() {
        assert_eq!(sub_langs("en, pt-BR", false), "en,en-.*,pt-BR");
        assert_eq!(sub_langs("en;ga", true), "en,en-US,en-GB,ga");
        assert_eq!(sub_langs("all", false), "all");
        assert_eq!(sub_langs(" , ", false), sub_langs("en", false));
    }

    #[test]
    fn extra_options() {
        assert_eq!(
            split_extra(r#"  -r 2M -o "D:\my dir\%(title)s.%(ext)s" --x="" "" "#).unwrap(),
            ["-r", "2M", "-o", r"D:\my dir\%(title)s.%(ext)s", "--x=", ""]
        );
        assert!(split_extra("").unwrap().is_empty());
        assert!(split_extra(r#"-o "abc"#).is_err());
        let a = args(Site::YouTube, |o| o.extra = "-r 2M".into());
        assert_eq!(a[a.len() - 4..a.len() - 1], ["-r", "2M", "--"]);
    }
}
