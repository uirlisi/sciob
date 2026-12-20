//! Recognise links to videos in pasted text.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Site {
    YouTube,
    Facebook,
    X,
    Rumble,
    BitChute,
    Odysee,
    /// Any other site, if the user allows those. yt-dlp may know it.
    Other,
}

impl Site {
    /// The sites Sciob knows.
    pub const ALL: [Site; 6] =
        [Site::YouTube, Site::Facebook, Site::X, Site::Rumble, Site::BitChute, Site::Odysee];

    pub fn name(self) -> &'static str {
        match self {
            Site::YouTube => "YouTube",
            Site::Facebook => "Facebook",
            Site::X => "X",
            Site::Rumble => "Rumble",
            Site::BitChute => "BitChute",
            Site::Odysee => "Odysee",
            Site::Other => "the site", // see Link::source
        }
    }

    fn domains(self) -> &'static [&'static str] {
        match self {
            Site::YouTube => &["youtube.com", "youtu.be", "youtube-nocookie.com"],
            Site::Facebook => &["facebook.com", "fb.watch", "fb.com"],
            Site::X => &["x.com", "twitter.com"],
            Site::Rumble => &["rumble.com"],
            Site::BitChute => &["bitchute.com"],
            Site::Odysee => &["odysee.com", "lbry.tv"],
            Site::Other => &[],
        }
    }

    /// What yt-dlp calls its parts for this site, in lower case. They're in
    /// its "download archive".
    pub fn extractors(self) -> &'static [&'static str] {
        match self {
            Site::YouTube => &["youtube"],
            Site::Facebook => &["facebook"],
            Site::X => &["twitter", "twitterbroadcast", "twitterspaces"],
            Site::Rumble => &["rumbleembed"],
            Site::BitChute => &["bitchute"],
            Site::Odysee => &["lbry"],
            Site::Other => &[], // see finish::key
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub url: String,
    pub site: Site,
}

/// What follows "https://".
fn after_scheme(url: &str) -> &str {
    url.split_once("://").map_or("", |(_, rest)| rest)
}

/// "vimeo.com:80/1" -> "vimeo.com"
fn host_of(rest: &str) -> String {
    rest.split(['/', '?', '#', ':']).next().unwrap_or("").to_ascii_lowercase()
}

impl Link {
    /// The site's name, or for other sites their address: "vimeo.com". Also
    /// tells those sites apart.
    pub fn source(&self) -> String {
        if self.site != Site::Other {
            return self.site.name().into();
        }
        let host = host_of(after_scheme(&self.url));
        host.strip_prefix("www.").map(String::from).unwrap_or(host)
    }
}

/// Something pasted that can't be downloaded, and why.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Rejected {
    pub text: String,
    pub reason: String,
}

/// "www.youtube.com" is in "youtube.com"; "notyoutube.com" isn't.
pub fn in_domain(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'))
}

fn site_of(host: &str) -> Option<Site> {
    Site::ALL.into_iter().find(|s| s.domains().iter().any(|d| in_domain(host, d)))
}

/// True for a link to a whole playlist or channel. yt-dlp's --no-playlist
/// doesn't limit these, so they'd download everything.
fn is_collection(site: Site, path: &str) -> bool {
    let starts = |with: &[&str]| with.iter().any(|p| path.starts_with(p));
    match site {
        Site::YouTube => {
            starts(&["/playlist", "/@", "/channel/", "/c/", "/user/"])
                // a channel's live stream is a single video
                && !path.trim_end_matches('/').ends_with("/live")
        }
        Site::BitChute => starts(&["/channel/", "/playlist/"]),
        // "/@name:1" is a channel, "/@name:1/title:2" a video.
        Site::Odysee => {
            starts(&["/$/playlist/", "/$/list/"]) || (starts(&["/@"]) && !path.trim_matches('/').contains('/'))
        }
        // For other sites, only yt-dlp can tell (see args.rs).
        Site::Facebook | Site::X | Site::Rumble | Site::Other => false,
    }
}

/// Links of a supported site that can't work, and why.
fn refuse(site: Site, path: &str) -> Option<&'static str> {
    match site {
        Site::X if !(path.contains("/status/") || path.starts_with("/statuses/") || path.starts_with("/i/")) => {
            Some("Not a link to a post. Open the post on X and copy its link.")
        }
        // Rumble answers "too many requests" to yt-dlp for these.
        Site::Rumble if ["/c/", "/user/"].iter().any(|p| path.starts_with(p)) => {
            Some("Whole Rumble channels can't be downloaded. Use the links of the videos.")
        }
        _ => None,
    }
}

/// True if --yes-playlist can make this link more than one video.
pub fn is_playlist(link: &Link) -> bool {
    let rest = after_scheme(&link.url);
    let path = &rest[rest.find('/').unwrap_or(rest.len())..];
    is_collection(link.site, path.split(['?', '#']).next().unwrap_or(""))
        || (link.site == Site::YouTube && (path.contains("?list=") || path.contains("&list=")))
}

fn parse_one(word: &str, playlist: bool, others: bool) -> Result<Link, String> {
    let lower = word.to_ascii_lowercase();
    let (scheme, rest) = if lower.starts_with("https://") {
        ("https://", &word[8..])
    } else if lower.starts_with("http://") {
        ("http://", &word[7..])
    } else if lower.contains("://") && !lower.contains(['?', '#']) {
        return Err("Not a web link.".into());
    } else {
        ("https://", word) // "youtu.be/…" copied without its scheme
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if !authority.contains('.') || authority.contains(['@', '\\']) {
        return Err("Not a web link.".into());
    }
    let host = host_of(authority);
    if !host.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || "-_".contains(c))) {
        return Err("Not a web link.".into());
    }
    let site = match site_of(&host) {
        Some(site) => site,
        None if others => Site::Other,
        None => return Err("Sciob doesn't know this site. To try it anyway, turn on “Allow other sites” in Setup.".into()),
    };
    let link = Link { url: format!("{scheme}{rest}"), site };
    let path = tail.split(['?', '#']).next().unwrap_or("");
    // Other sites may have their videos at "/?v=1".
    let place = if site == Site::Other { tail } else { path };
    if place.trim_matches('/').is_empty() {
        return Err(format!("This is {}'s home page, not a video.", link.source()));
    }
    if let Some(reason) = refuse(site, path) {
        return Err(reason.into());
    }
    if !playlist && is_collection(site, path) {
        return Err("This is a whole playlist or channel. Tick “Whole playlist” to download all of it.".into());
    }
    Ok(link)
}

/// Split pasted text into links and rejects. Repeats are dropped. `others`
/// also takes links to sites Sciob doesn't know.
pub fn parse(text: &str, playlist: bool, others: bool) -> (Vec<Link>, Vec<Rejected>) {
    let mut links: Vec<Link> = Vec::new();
    let mut rejected: Vec<Rejected> = Vec::new();
    for word in text.split_whitespace() {
        let word = word.trim_matches(|c| "<>\"'“”,;".contains(c));
        if word.is_empty() {
            continue;
        }
        match parse_one(word, playlist, others) {
            Ok(link) if links.contains(&link) => {}
            Ok(link) => links.push(link),
            Err(reason) => rejected.push(Rejected { text: word.to_string(), reason }),
        }
    }
    (links, rejected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(text: &str) -> Vec<(String, Site)> {
        let (links, rejected) = parse(text, false, false);
        assert_eq!(rejected, [], "{text}");
        links.into_iter().map(|l| (l.url, l.site)).collect()
    }

    #[test]
    fn links_to_more_than_one_video() {
        let many = |url: &str| is_playlist(&parse(url, true, false).0[0]);
        for url in [
            "https://www.youtube.com/@nasa",
            "https://youtube.com/playlist?list=PL1",
            "youtu.be/a?t=1&list=PL1",
            "https://www.bitchute.com/channel/bitchute/",
            "https://odysee.com/@lbry:3f",
            "https://odysee.com/@lbry:3f/?view=about",
            "https://odysee.com/$/playlist/ffef78",
        ] {
            assert!(many(url), "{url}");
        }
        for url in [
            "https://www.youtube.com/watch?v=a",
            "https://www.youtube.com/@nasa/live",
            "https://fb.watch/a/",
            "https://odysee.com/@lbry:3f/odysee:7",
            "https://x.com/a/status/1",
        ] {
            assert!(!many(url), "{url}");
        }
    }

    #[test]
    fn accepts_every_site() {
        for url in [
            "https://www.youtube.com/watch?v=jNQXAC9IVRw&list=PL1",
            "https://youtu.be/jNQXAC9IVRw?t=3",
            "https://m.youtube.com/shorts/abc",
            "https://www.youtube.com/@nasa/live",
        ] {
            assert_eq!(ok(url), [(url.to_string(), Site::YouTube)]);
        }
        for url in ["https://www.facebook.com/cnn/videos/1/", "https://fb.watch/abc/", "http://m.facebook.com/reel/1"] {
            assert_eq!(ok(url), [(url.to_string(), Site::Facebook)]);
        }
        for (url, site) in [
            ("https://x.com/SpaceX/status/2077785645645209727?s=20", Site::X),
            ("https://mobile.twitter.com/a/status/1/video/2", Site::X),
            ("https://x.com/i/status/1", Site::X),
            ("https://x.com/i/spaces/1OwxWwQOPlNxQ", Site::X),
            ("https://rumble.com/vdmum1-moose-the-dog.html?e9s=src_v1", Site::Rumble),
            ("https://rumble.com/embed/v5pv5f", Site::Rumble),
            ("https://www.bitchute.com/video/UGlrF9o9b-Q/", Site::BitChute),
            ("https://odysee.com/@lbry:3f/odysee:7", Site::Odysee),
            ("https://lbry.tv/Episode-1:e7", Site::Odysee),
        ] {
            assert_eq!(ok(url), [(url.to_string(), site)]);
        }
        assert_eq!(ok("youtu.be/abc")[0].0, "https://youtu.be/abc");
    }

    #[test]
    fn splits_and_drops_repeats() {
        let links = ok("<https://youtu.be/a>,\r\n  https://youtu.be/b https://youtu.be/a\n");
        assert_eq!(links.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["https://youtu.be/a", "https://youtu.be/b"]);
    }

    #[test]
    fn rejects_everything_else() {
        for text in [
            "https://vimeo.com/1",
            "https://notyoutube.com/watch?v=1",
            "https://youtube.com.evil.example/watch?v=1",
            "https://youtube.com@evil.example/x",
            "https://evil.example\\youtube.com/x",
            "file:///C:/youtube.com/x",
            "--exec",
            "hello",
            "https://www.youtube.com/",
            "https://x.com/",
            "https://x.com/nasa",
            "https://netflix.com/a/status/1",
            "https://rumble.com/c/Someone",
            "https://rumble.com/user/someone",
        ] {
            let (links, rejected) = parse(text, false, false);
            assert!(links.is_empty() && rejected.len() == 1, "{text}");
        }
    }

    #[test]
    fn collections_need_the_playlist_option() {
        for url in [
            "https://www.youtube.com/playlist?list=PL1",
            "https://www.youtube.com/@nasa",
            "https://youtube.com/channel/UC1/videos",
            "https://www.bitchute.com/channel/bitchute/",
            "https://odysee.com/@lbry:3f",
        ] {
            assert!(parse(url, false, false).1[0].reason.contains("Whole playlist"));
            assert_eq!(parse(url, true, false).0.len(), 1);
        }
    }

    #[test]
    fn other_sites_only_if_allowed() {
        for (url, source) in [
            ("https://vimeo.com/1", "vimeo.com"),
            ("http://WWW.Example.org:8080/?v=1", "example.org"),
            ("https://notyoutube.com/watch?v=1", "notyoutube.com"),
            ("https://youtube.com.evil.example/watch?v=1", "youtube.com.evil.example"),
        ] {
            assert!(parse(url, false, false).1[0].reason.contains("Allow other sites"), "{url}");
            let (links, rejected) = parse(url, false, true);
            assert!(rejected.is_empty(), "{url}");
            assert_eq!((links[0].url.as_str(), links[0].site, links[0].source().as_str()), (url, Site::Other, source));
            assert!(!is_playlist(&links[0]));
        }
        for text in [
            "https://vimeo.com/",
            "https://youtube.com@evil.example/x",
            "https://evil.example\\youtube.com/x",
            "file:///C:/youtube.com/x",
            "--exec",
            "hello",
            "Mr./Mrs.",
            "https://x.com/nasa",
            "https://www.youtube.com/@nasa",
        ] {
            assert_eq!(parse(text, false, true).1.len(), 1, "{text}");
        }
        assert_eq!(parse("https://youtu.be/a", false, true).0[0].source(), "YouTube");
    }
}
