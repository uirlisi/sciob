//! Match yt-dlp's errors to a plain explanation and something to do about it.
//! Grew out of the HINTS table in the yt.py wrapper.

use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use serde::Serialize;

use crate::links::Site;

/// What the failure popup shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnosis {
    /// A few words, also shown on the download's row.
    pub title: String,
    pub what: String,
    pub advice: String,
    /// The button that does it: "update", "cookies", "retryWithCookies",
    /// "ffmpeg", "retry", or "" for none.
    pub action: &'static str,
    /// The site's other downloads would fail too: hold them.
    pub pause_site: bool,
}

/// What decides between "add cookies" and "renew cookies".
#[derive(Clone, Copy, Debug)]
pub struct Context<'a> {
    pub site: Site,
    /// What to call it: see Link::source.
    pub name: &'a str,
    pub used_cookies: bool,
    /// A cookies file is chosen for this site.
    pub have_cookies: bool,
}

/// Where a rule looks. yt-dlp's warnings mention cookies and formats even
/// when the cause is something else, so most rules read only ERROR lines.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Errors,
    Everything,
}

#[derive(Clone, Copy)]
enum Kind {
    Gone,
    BadLink,
    DiskFull,
    Folder,
    BadOption,
    CookiesRevoked,
    NotABot,
    SignIn,
    FacebookHidden,
    XHidden,
    Subtitles,
    RateLimit,
    Region,
    NotYet,
    Drm,
    NoFfmpeg,
    PlayerChanged,
    Refused,
    NoFormat,
    Offline,
    Convert,
    SiteChanged,
    Live,
}

/// First match wins, so the order matters: causes that no sign-in or update
/// can fix come first, then root causes, then general symptoms.
static RULES: LazyLock<Vec<(Regex, Look, Kind)>> = LazyLock::new(|| {
    use Kind::*;
    use Look::*;
    [
        (r"no space left on device|not enough space on the disk|Errno 28", Errors, DiskFull),
        (r"Permission denied|Access is denied|Errno 13|unable to create directory|couldn't be moved to|WinError (3|5|21|53|67)\b", Errors, Folder),
        (r"^yt-dlp(\.exe)?: error:", Everything, BadOption),
        (r"looks truncated|Incomplete YouTube ID|is not a valid URL|Unsupported URL", Errors, BadLink),
        (r"has been removed|account .*terminated|no longer available|This video is unavailable|playlist does not exist", Errors, Gone),
        (r"cookies are no longer valid|cookies have (likely )?been rotated", Everything, CookiesRevoked),
        (r"confirm you.re not a bot", Everything, NotABot),
        (r"Unable to download video subtitles", Errors, Subtitles),
        (r"HTTP Error 429|Too Many Requests|rate.?limited|temporarily blocked", Errors, RateLimit),
        (r"available in your (country|region|location)|geo.?restrict", Errors, Region),
        (r"Premieres in|will begin in|live event (will|has not)", Errors, NotYet),
        (r"DRM protect", Errors, Drm),
        (
            r"Private video|members-only|Join this channel|age-restricted|confirm your age|log ?in (is )?required|requires authentication|not authorized to view|only available for registered users|you must log in|only works when logged.in",
            Errors,
            SignIn,
        ),
        (r"\[facebook.*(No video found|Cannot parse data|login|not available)", Errors, FacebookHidden),
        (r"\[twitter.*No video could be found", Errors, XHidden),
        (r"(ffmpeg|ffprobe).{0,20}not (found|installed)", Errors, NoFfmpeg),
        (
            r"Only images are available|(n challenge|signature) solving failed|\[jsc\].*(fail|error)|nsig extraction failed",
            Everything,
            PlayerChanged,
        ),
        (r"HTTP Error 403", Errors, Refused),
        (r"Requested format is not available", Errors, NoFormat),
        (r"Video (is )?unavailable|Unable to download (webpage|[\w ]*JSON[\w ]*): HTTP Error 404", Errors, Gone),
        (
            r"getaddrinfo|Failed to resolve|Failed to establish|Unable to connect|timed out|Connection (reset|aborted)|Network is unreachable|WinError 100\d\d|Remote end closed",
            Errors,
            Offline,
        ),
        (r"Postprocessing:|Conversion failed", Errors, Convert),
        (r"Unable to extract|please report this issue", Errors, SiteChanged),
        (r"does not pass filter \(!is_live\)", Everything, Live), // NOT_LIVE in args.rs
    ]
    .into_iter()
    .map(|(pattern, look, kind)| {
        let regex = RegexBuilder::new(pattern).case_insensitive(true).multi_line(true).build();
        (regex.expect("valid pattern"), look, kind)
    })
    .collect()
});

pub fn diagnose(log: &[String], cx: Context) -> Diagnosis {
    let all = log.join("\n");
    let errors = log.iter().filter(|l| l.starts_with("ERROR:")).map(String::as_str).collect::<Vec<_>>().join("\n");
    let rule = RULES.iter().find(|(re, look, _)| re.is_match(if *look == Look::Errors { &errors } else { &all }));
    if let Some((_, _, kind)) = rule {
        return explain(*kind, cx);
    }
    let said = errors.lines().last().map(|l| l.trim_start_matches("ERROR:").trim().to_string());
    Diagnosis {
        title: "Download failed".into(),
        what: said.unwrap_or_else(|| "yt-dlp stopped without saying why.".into()),
        advice: "Try again. If it keeps failing, update yt-dlp: the sites change often, and a fix usually follows \
                 within days. The details below show the full log."
            .into(),
        action: "update",
        pause_site: false,
    }
}

/// The chosen cookies file was moved or can't be opened.
pub fn cookies_unreadable(site: Site) -> Diagnosis {
    Diagnosis {
        title: "Cookies file not found".into(),
        what: format!("The {} cookies file chosen in Setup was moved, deleted or can't be opened.", site.name()),
        advice: "Choose it again, or untick “Use cookies”.".into(),
        action: "cookies",
        pause_site: false,
    }
}

fn explain(kind: Kind, cx: Context) -> Diagnosis {
    let site = cx.name;
    // For failures that need a signed-in account.
    let (cookie_action, cookie_advice) = if !Site::WITH_COOKIES.contains(&cx.site) {
        ("", format!("Sciob can't sign in to {site}."))
    } else if cx.used_cookies {
        (
            "cookies",
            format!(
                "Your {site} cookies were used, so the login has probably ended, or that account can't see this \
                 video. Export a fresh cookies file and choose it in Setup."
            ),
        )
    } else if cx.have_cookies {
        (
            "retryWithCookies",
            format!("You have a {site} cookies file, but this download didn't use it. Try again with it."),
        )
    } else {
        (
            "cookies",
            format!(
                "Export a cookies file from a browser signed in to {site}, then choose it in Setup. Setup explains how."
            ),
        )
    };
    let d = |title: &str, what: &str, advice: &str, action: &'static str| Diagnosis {
        title: title.into(),
        what: what.into(),
        advice: advice.into(),
        action,
        pause_site: false,
    };
    match kind {
        Kind::Gone => d(
            "Video unavailable",
            "The video or playlist was removed, or the link is wrong.",
            "Open the link in your browser to check it.",
            "",
        ),
        Kind::BadLink if cx.site == Site::Other => d(
            "No video found",
            &format!("yt-dlp doesn't know {site}, or found no video on this page."),
            "Check that the link leads to the page of one video. Not every site works.",
            "",
        ),
        Kind::BadLink => d(
            "Link not recognised",
            "The link is incomplete or doesn't lead to a video.",
            "Copy it again from the browser's address bar or the Share button.",
            "",
        ),
        Kind::DiskFull => d(
            "Disk full",
            "There isn't enough free space for this download.",
            "Free some space and try again, or choose a folder on another drive and add the link again.",
            "retry",
        ),
        Kind::Folder => d(
            "Can't write to the folder",
            "Windows didn't let Sciob save in the chosen folder.",
            "Check that the drive is connected and that you can create files there. If the video already exists, \
             close any player that has it open.",
            "retry",
        ),
        Kind::BadOption => d(
            "Extra option not accepted",
            "yt-dlp doesn't understand one of the extra options under Advanced.",
            "Correct or clear that box, then try again. The details below name the option.",
            "retry",
        ),
        Kind::CookiesRevoked => d(
            "Cookies no longer valid",
            &format!(
                "{site} has ended the login in your cookies file. It does this when the same browser session stays \
                 in use after the export."
            ),
            "Export the cookies again from a private window, and close that window straight away. Setup explains how.",
            "cookies",
        ),
        Kind::NotABot => Diagnosis {
            pause_site: true,
            ..d(
                &format!("{site} wants you to sign in"),
                &format!(
                    "{site} suspects automated downloads from your internet connection and asks to confirm you're \
                     not a bot."
                ),
                &format!(
                    "{cookie_advice} Waiting a few hours or using another connection, such as a phone hotspot, can \
                     also help."
                ),
                cookie_action,
            )
        },
        Kind::SignIn => d(
            "Needs a signed-in account",
            "The video is private, age-restricted or for members only.",
            &cookie_advice,
            cookie_action,
        ),
        Kind::FacebookHidden => d(
            "Facebook didn't show the video",
            "The post isn't public, has no video in it, or the link is wrong. Facebook doesn't say which.",
            &format!(
                "Open the link in a private browser window. If you see the video there, update yt-dlp. If you \
                 don't, it needs an account. {cookie_advice}"
            ),
            cookie_action,
        ),
        Kind::XHidden => d(
            "X didn't show a video",
            "The post has no video in it, was deleted, or is shown only to signed-in accounts. X doesn't say which.",
            &format!(
                "Open the link in a private browser window. If the post isn't shown there, it needs an account. \
                 {cookie_advice}"
            ),
            cookie_action,
        ),
        Kind::Subtitles => d(
            "Subtitles couldn't be downloaded",
            &format!("{site} refused the subtitles, which stopped the download."),
            "Untick “Subtitles” (or “Include automatic ones”) and try again.",
            "retry",
        ),
        Kind::RateLimit => Diagnosis {
            pause_site: true,
            ..d(
                "Too many requests",
                &format!("{site} is temporarily limiting your connection."),
                "Wait an hour or more, or use another connection, then try again.",
                "",
            )
        },
        Kind::Region => d(
            "Not available in your country",
            "The uploader or the site blocks this video where you are.",
            "Sciob can't get around this.",
            "",
        ),
        Kind::NotYet => d(
            "Not started yet",
            "This is an upcoming live stream or premiere.",
            "Try again once it has finished.",
            "retry",
        ),
        Kind::Drm => d(
            "Copy-protected",
            "The video is protected with DRM, which yt-dlp doesn't handle.",
            "It can't be downloaded.",
            "",
        ),
        Kind::NoFfmpeg => d(
            "FFmpeg is missing",
            "FFmpeg joins picture and sound and converts audio. yt-dlp couldn't find it.",
            "Install it, then try again.",
            "ffmpeg",
        ),
        Kind::PlayerChanged => d(
            "YouTube changed its player",
            "yt-dlp couldn't work out where the video files are. This happens from time to time.",
            "Update yt-dlp. If it's already the latest version, choose “Try nightly” in Setup. Also check there that \
             Deno is installed.",
            "update",
        ),
        Kind::Refused if cx.site == Site::Other => d(
            &format!("{site} refused the download"),
            "The server answered “403 Forbidden”. Some sites do that to anything but a browser.",
            "Type --impersonate chrome in the box under Advanced, which makes yt-dlp connect like a browser. Then try \
             again, and clear the box afterwards.",
            "retry",
        ),
        Kind::Refused => d(
            &format!("{site} refused the download"),
            "The server answered “403 Forbidden”.",
            "Try again. If it keeps happening, update yt-dlp.",
            "update",
        ),
        Kind::NoFormat => d(
            "That format isn't offered",
            "The video doesn't come in the format the options ask for.",
            "Choose another format or quality, and check the extra options under Advanced.",
            "retry",
        ),
        Kind::Offline => d(
            "Connection problem",
            &format!("{site} couldn't be reached, or the connection dropped."),
            "Check your internet connection, then try again. The download continues where it stopped.",
            "retry",
        ),
        Kind::Convert => d(
            "Couldn't finish the file",
            "The download worked, but FFmpeg couldn't join or convert it.",
            "Try again, or choose MKV, which accepts almost anything.",
            "retry",
        ),
        Kind::Live => d(
            "Live stream",
            "It has no set end, so the other downloads would wait for it forever.",
            "Try again once it's over, if the site keeps a recording.",
            "retry",
        ),
        Kind::SiteChanged => d(
            &format!("{site} changed something"),
            "yt-dlp couldn't read the page.",
            "Update yt-dlp. If it's already the latest version, choose “Try nightly” in Setup.",
            "update",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const YT: Context = Context { site: Site::YouTube, name: "YouTube", used_cookies: false, have_cookies: false };
    const FB: Context = Context { site: Site::Facebook, name: "Facebook", used_cookies: false, have_cookies: false };

    const OTHER: Context = Context { site: Site::Other, name: "vimeo.com", used_cookies: false, have_cookies: false };

    fn on(site: Site) -> Context<'static> {
        Context { site, name: site.name(), ..YT }
    }

    fn title(log: &str, cx: Context) -> String {
        diagnose(&log.lines().map(String::from).collect::<Vec<_>>(), cx).title
    }

    /// Messages captured from yt-dlp 2026.12.12.
    #[test]
    fn real_messages() {
        const C: &str = "Use --cookies-from-browser or --cookies for the authentication. See  https://github.com/yt-dlp/yt-dlp/wiki/FAQ#how-do-i-pass-cookies-to-yt-dlp";
        let private = format!(
            "WARNING: [youtube] y: One or more player clients are being asked to sign in; some formats may be missing. {C}\n\
             ERROR: [youtube] y: Private video. If the owner of this video has granted you access, please sign in. {C}"
        );
        let facebook = format!(
            "ERROR: [facebook] 1: No video found. Check if this post is accessible in your browser without being \
             logged-in. If it is not, then use {C}. Otherwise, please report this issue on  https://github.com/yt-dlp/yt-dlp/issues"
        );
        for (log, cx, want) in [
            ("ERROR: [youtube] aaaaaaaaaaa: This video is unavailable", YT, "Video unavailable"),
            ("ERROR: [youtube:truncated_id] jN: Incomplete YouTube ID jN. URL https://x looks truncated.", YT, "Link not recognised"),
            (&private, YT, "Needs a signed-in account"),
            ("ERROR: [youtube:tab] PL: YouTube said: The playlist does not exist.", YT, "Video unavailable"),
            ("ERROR: [youtube] 7: This video has been removed for violating YouTube's policy on nudity or sexual content", YT, "Video unavailable"),
            ("ERROR: [youtube] j: Requested format is not available. Use --list-formats for a list of available formats", YT, "That format isn't offered"),
            (&facebook, FB, "Facebook didn't show the video"),
            ("ERROR: [twitter] 20: No video could be found in this tweet", on(Site::X), "X didn't show a video"),
            ("ERROR: [BitChute] aaaaaaaaaaaa: Unable to download media API JSON: HTTP Error 404: Not Found (caused by <HTTPError 404: Not Found>)", on(Site::BitChute), "Video unavailable"),
            ("ERROR: Unsupported URL: https://odysee.com/@nobody:1/not-a-real-video-zzz:1", on(Site::Odysee), "Link not recognised"),
            ("ERROR: [RumbleEmbed] vb0ofn: Unable to download JSON metadata: HTTP Error 403: Forbidden (caused by <HTTPError 403: Forbidden>)", on(Site::Rumble), "Rumble refused the download"),
            ("ERROR: [youtube] j: Unable to download API page: ('Unable to connect to proxy', NewConnectionError(\"Failed to establish a new connection: [WinError 10061] No connection\"))", YT, "Connection problem"),
            ("\nUsage: yt-dlp.exe [OPTIONS] URL [URL...]\n\nyt-dlp.exe: error: no such option: --bogus-option", YT, "Extra option not accepted"),
        ] {
            assert_eq!(title(log, cx), want, "{log}");
        }
    }

    #[test]
    fn sites_sciob_does_not_know() {
        for (log, want) in [
            ("ERROR: Unsupported URL: https://vimeo.com/x", "No video found"),
            ("ERROR: [vimeo] 76979871: The web client only works when logged-in. Use --cookies, --cookies-from-browser", "Needs a signed-in account"),
            ("ERROR: [generic] Unable to download webpage: HTTP Error 403: Forbidden (caused by <HTTPError 403: Forbidden>)", "vimeo.com refused the download"),
            ("ERROR: [DRM] The requested site is known to use DRM protection. It will NOT be supported.", "Copy-protected"),
            ("[download] T does not pass filter (!is_live), skipping ..\nERROR: yt-dlp finished without downloading a file.", "Live stream"),
        ] {
            assert_eq!(title(log, OTHER), want, "{log}");
        }
    }

    /// Every message the yt.py wrapper recognised is still recognised.
    #[test]
    fn wrapper_hints() {
        for (line, want) in [
            ("WARNING: [youtube] The provided YouTube account cookies are no longer valid.\nERROR: [youtube] x: oops", "Cookies no longer valid"),
            ("ERROR: [youtube] x: Sign in to confirm you’re not a bot. Use --cookies", "YouTube wants you to sign in"),
            ("ERROR: [youtube] x: Sign in to confirm you're not a bot", "YouTube wants you to sign in"),
            ("WARNING: Only images are available for download.\nERROR: [youtube] x: Requested format is not available", "YouTube changed its player"),
            ("WARNING: [youtube] x: n challenge solving failed: Some formats may be missing\nERROR: unable to download video data: HTTP Error 403: Forbidden", "YouTube changed its player"),
            ("ERROR: unable to download video data: HTTP Error 403: Forbidden", "YouTube refused the download"),
            ("ERROR: [youtube] x: Unable to download webpage: HTTP Error 429: Too Many Requests", "Too many requests"),
            ("ERROR: Postprocessing: ffprobe and ffmpeg not found. Please install or provide the path", "FFmpeg is missing"),
            ("ERROR: You have requested merging of multiple formats but ffmpeg is not installed. Aborting", "FFmpeg is missing"),
            ("ERROR: [youtube] x: Sign in to confirm your age. This video may be inappropriate", "Needs a signed-in account"),
            ("ERROR: [youtube] x: Join this channel to get access to members-only content", "Needs a signed-in account"),
            ("ERROR: [youtube] x: Video unavailable", "Video unavailable"),
        ] {
            assert_eq!(title(line, YT), want, "{line}");
        }
    }

    #[test]
    fn other_causes() {
        for (line, want) in [
            ("ERROR: Unable to download video subtitles for 'en': HTTP Error 429: Too Many Requests", "Subtitles couldn't be downloaded"),
            ("ERROR: unable to write data: [Errno 28] No space left on device", "Disk full"),
            ("ERROR: unable to open for writing: [Errno 13] Permission denied: 'x'", "Can't write to the folder"),
            ("ERROR: [youtube] x: Video unavailable. The uploader has not made this video available in your country", "Not available in your country"),
            ("ERROR: [youtube] x: Premieres in 3 hours", "Not started yet"),
            ("ERROR: Postprocessing: Conversion failed!", "Couldn't finish the file"),
        ] {
            assert_eq!(title(line, YT), want, "{line}");
        }
        // Unknown: the message itself is shown.
        let d = diagnose(&["ERROR: something new".into()], YT);
        assert_eq!((d.title.as_str(), d.what.as_str()), ("Download failed", "something new"));
        assert!(diagnose(&[], YT).what.contains("without saying why"));
    }

    #[test]
    fn cookie_advice_follows_the_situation() {
        let log = ["ERROR: [youtube] x: Sign in to confirm you're not a bot".to_string()];
        let action = |used_cookies, have_cookies| {
            diagnose(&log, Context { used_cookies, have_cookies, ..YT }).action
        };
        assert_eq!(action(false, false), "cookies");
        assert_eq!(action(false, true), "retryWithCookies");
        assert_eq!(action(true, true), "cookies");
        assert!(diagnose(&log, YT).pause_site);

        let log = ["ERROR: [twitter] 1: This tweet requires authentication. Use --cookies".to_string()];
        let d = diagnose(&log, on(Site::X));
        assert_eq!((d.title.as_str(), d.action), ("Needs a signed-in account", "cookies"));
        let d = diagnose(&["ERROR: [RumbleEmbed] 1: Private video".to_string()], on(Site::Rumble));
        assert_eq!(d.action, "", "Setup has no cookies file for Rumble");
    }
}
