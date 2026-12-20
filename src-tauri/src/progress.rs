//! Understand the lines yt-dlp prints (see the templates in `args.rs`).

use std::path::Path;

use serde_json::Value;

use crate::args::{TAG_DOWNLOAD, TAG_FILE, TAG_INFO, TAG_POSTPROCESS};

/// What yt-dlp says about a video before downloading it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub id: String,
    pub title: String,
    /// The part of yt-dlp that knows the video's site.
    pub extractor: String,
    /// What the names of its files start with, as yt-dlp will write them.
    pub stem: String,
    /// Only in a playlist.
    pub index: Option<u64>,
    pub count: Option<u64>,
    /// The playlist holds more than what was asked for, or may do.
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// A video is about to download.
    Info(Info),
    Download { phase: &'static str, percent: Option<f64>, speed: Option<f64>, eta: Option<f64> },
    /// A step after the download: joining, converting…
    Step(&'static str),
    /// A finished file, at its final place.
    File(String),
    /// Anything else, for the log.
    Text(String),
}

fn step_name(postprocessor: &str) -> &'static str {
    match postprocessor {
        "Merger" => "Joining video and audio",
        "ExtractAudio" => "Converting audio",
        "EmbedThumbnail" | "ThumbnailsConvertor" => "Adding the thumbnail",
        "EmbedSubtitle" => "Adding subtitles",
        "SponsorBlock" | "ModifyChapters" => "Removing sponsor segments",
        "MoveFiles" => "Moving into place",
        _ => "Finishing",
    }
}

fn parse_tagged(line: &str) -> Option<Line> {
    let json = |tag: &str| line.strip_prefix(tag).and_then(|s| serde_json::from_str::<Value>(s).ok());
    if let Some(text) = line.strip_prefix(TAG_DOWNLOAD) {
        // yt-dlp writes NA, which isn't JSON, for a codec it doesn't know
        // (and for subtitles, which have none).
        let v: Value = serde_json::from_str(&text.replace(":NA", ":null")).ok()?;
        let p = &v["p"];
        let total = p["total_bytes"].as_f64().or(p["total_bytes_estimate"].as_f64()).filter(|t| *t > 0.0);
        let percent = match p["status"].as_str() {
            Some("finished") => Some(100.0),
            _ => p["downloaded_bytes"].as_f64().zip(total).map(|(d, t)| (d / t * 100.0).min(100.0)),
        };
        let phase = match (v["v"].as_str(), v["a"].as_str()) {
            (Some("none"), _) => "Downloading audio",
            (Some(_), Some("none")) => "Downloading video",
            _ => "Downloading",
        };
        return Some(Line::Download { phase, percent, speed: p["speed"].as_f64(), eta: p["eta"].as_f64() });
    }
    if let Some(v) = json(TAG_INFO) {
        let text = |key: &str| v[key].as_str().unwrap_or("").to_string();
        let (index, count) = (v["playlist_index"].as_u64(), v["n_entries"].as_u64());
        let stem = Path::new(v["filename"].as_str().unwrap_or("")).file_stem().unwrap_or_default();
        return Some(Line::Info(Info {
            id: text("id"),
            title: text("title"),
            extractor: text("extractor_key"),
            stem: stem.to_string_lossy().into_owned(),
            index,
            count,
            // Sites don't always say how many there are.
            more: index.is_some() && v["playlist_count"].as_u64().is_none_or(|all| all > count.unwrap_or(1)),
        }));
    }
    if let Some(v) = json(TAG_POSTPROCESS) {
        return Some(Line::Step(step_name(v["postprocessor"].as_str()?)));
    }
    json(TAG_FILE)?.as_str().map(|p| Line::File(p.to_string()))
}

pub fn parse(line: &str) -> Line {
    parse_tagged(line).unwrap_or_else(|| Line::Text(line.to_string()))
}

/// For the line that says a video was skipped, because it's on the list of
/// those already downloaded: its id, or "" if the line has only the title.
/// With both, it's "id: title has already...".
pub fn skipped(text: &str) -> Option<&str> {
    let rest = text.strip_suffix("has already been recorded in the archive")?.strip_prefix("[download] ")?;
    Some(rest.split_once(": ").map_or("", |(id, _)| id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_videos() {
        assert_eq!(skipped("[download] jNQXAC9IVRw: has already been recorded in the archive"), Some("jNQXAC9IVRw"));
        assert_eq!(skipped("[download] Ads/a b.mpg: Ad: the first has already been recorded in the archive"), Some("Ads/a b.mpg"));
        assert_eq!(skipped("[download] Me at the zoo has already been recorded in the archive"), Some(""));
        assert_eq!(skipped("[download] x.mp4 has already been downloaded"), None);
    }

    #[test]
    fn real_lines() {
        assert_eq!(
            parse(r#"[sciob:info] {"id": "jNQXAC9IVRw", "title": "Me at the zoo"}"#),
            Line::Info(Info { id: "jNQXAC9IVRw".into(), title: "Me at the zoo".into(), ..Default::default() })
        );
        let info = |rest: &str| match parse(&format!(r#"[sciob:info] {{"id": "a.b", "title": "T"{rest}}}"#)) {
            Line::Info(info) => info,
            other => panic!("{other:?}"),
        };
        let one = info(r#", "extractor_key": "Vimeo", "filename": "D:\\v\\sciob-a.b.mp4", "playlist_index": 1, "n_entries": 1"#);
        assert_eq!((one.extractor.as_str(), one.stem.as_str(), one.more), ("Vimeo", "sciob-a.b", true));
        assert!(info(r#", "playlist_index": 1, "n_entries": 1, "playlist_count": 12"#).more);
        assert!(!info(r#", "playlist_index": 1, "n_entries": 1, "playlist_count": 1"#).more);
        assert!(!info("").more);
        assert_eq!(
            parse(r#"[sciob:dl] {"p":{"status": "downloading", "downloaded_bytes": 1024, "total_bytes": 4096, "speed": 600.5, "eta": 1},"v":"avc1.64","a":"none"}"#),
            Line::Download { phase: "Downloading video", percent: Some(25.0), speed: Some(600.5), eta: Some(1.0) }
        );
        assert_eq!(
            parse(r#"[sciob:dl] {"p":{"status": "downloading", "downloaded_bytes": 1024},"v":"none","a":"opus"}"#),
            Line::Download { phase: "Downloading audio", percent: None, speed: None, eta: None }
        );
        assert_eq!(
            parse(r#"[sciob:dl] {"p":{"status": "finished", "downloaded_bytes": 4263, "total_bytes": 4263},"v":NA,"a":NA}"#),
            Line::Download { phase: "Downloading", percent: Some(100.0), speed: None, eta: None }
        );
        assert_eq!(
            parse(r#"[sciob:pp] {"status": "started", "postprocessor": "Merger"}"#),
            Line::Step("Joining video and audio")
        );
        assert_eq!(parse(r#"[sciob:file] "C:\\v\\Físeán.mp4""#), Line::File(r"C:\v\Físeán.mp4".into()));
    }

    #[test]
    fn anything_else_is_text() {
        for line in ["[youtube] abc: Downloading webpage", "[sciob:dl] {broken", "[sciob:file] NA"] {
            assert_eq!(parse(line), Line::Text(line.into()));
        }
    }
}
