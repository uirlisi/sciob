//! File names: turn a video's title into a short one, and make any text safe
//! to use as a Windows file name. Names here never include the extension.

use std::path::Path;
use std::sync::LazyLock;

use regex::{Captures, Regex};


/// Suggested names are cut to about this many characters.
const MAX_SUGGESTED: usize = 80;
/// The longest name to accept, in the UTF-16 units Windows counts.
const MAX_NAME: usize = 150;
/// Many programs can't open paths longer than this.
const MAX_PATH: usize = 255;

const SEPARATORS: &[char] = &['-', '–', '—', '|', '·', '•', '~', ':', ';', ',', '_', ' '];

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

/// "1.2M views · 3K reactions | " in front of many Facebook titles.
static COUNTS: LazyLock<Regex> = LazyLock::new(|| {
    let one = r"[\d.,]+\s?[KMB]?\s+(?:views?|plays?|reactions?|comments?|shares?)";
    re(&format!(r"(?i)^\s*{one}(?:\s*·\s*{one})*\s*\|\s*"))
});
/// "#shorts", but not "#1". Keeps the space before it.
static HASHTAG: LazyLock<Regex> = LazyLock::new(|| re(r"(^|\s)#[\p{L}\p{M}\p{N}_]*\p{L}[\p{L}\p{M}\p{N}_]*"));
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| re(r"\(([^()]*)\)|\[([^\[\]]*)\]|【([^【】]*)】|\{([^{}]*)\}"));
/// What remains between two removed parts: " | | ".
static DOUBLE_SEPARATOR: LazyLock<Regex> = LazyLock::new(|| re(r"(\s[-–—|·•])(?:\s+[-–—|·•])+(\s|$)"));
/// The last part of "Song | Official Video".
static LAST_PART: LazyLock<Regex> = LazyLock::new(|| re(r"^(.*\S)\s+([-–—|·•])\s+([^|·•]+?)\s*$"));

/// Words that say nothing about the video when a bracket holds only them.
const NOISE: &[&str] = &[
    "official", "oficial", "officiel", "offizielles", "music", "lyric", "lyrics", "video", "videoclip", "clip", "audio",
    "visualizer", "visualiser", "hd", "fhd", "uhd", "hq", "hdr", "2k", "4k", "8k", "fps", "remaster", "remastered",
    "full", "high", "quality", "in",
];

fn is_noise_word(word: &str) -> bool {
    let w = word.to_lowercase();
    let number_with = |unit: &str| w.strip_suffix(unit).is_some_and(|n| n.len() >= 2 && n.bytes().all(|b| b.is_ascii_digit()));
    NOISE.contains(&w.as_str()) || number_with("p") || number_with("fps")
}

fn is_noise(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).all(is_noise_word)
}

/// The same for a last part without brackets, where one common word may well
/// belong to the title ("Sony - Audio").
fn is_noise_ending(separator: &str, text: &str) -> bool {
    let site = matches!((separator, text.to_lowercase().as_str()), ("|", "facebook") | ("-", "youtube"));
    let telling = text.split_whitespace().count() > 1 || text.chars().any(|c| c.is_ascii_digit()) || text == "HD";
    site || (telling && is_noise(text))
}

fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0xE0020..=0xE007F | 0x20E3 | 0xFE0E | 0xFE0F)
}

fn without_emoji(text: &str) -> String {
    let mut after_emoji = false;
    text.chars()
        .filter(|&c| {
            // U+200D joins emoji into one picture, but some scripts need it.
            let drop = is_emoji(c) || (after_emoji && c == '\u{200D}');
            after_emoji = drop;
            !drop
        })
        .collect()
}

/// Direction marks and the like: invisible, and confusing in a file name.
fn is_invisible(c: char) -> bool {
    matches!(c as u32, 0x200B | 0x200E | 0x200F | 0x202A..=0x202E | 0x2060 | 0x2066..=0x2069 | 0xFEFF)
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(text: &str, max_utf16: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= max_utf16
        })
        .collect()
}

/// Cut at a word, and not inside a bracket.
fn shorten(text: &str) -> String {
    if text.chars().count() <= MAX_SUGGESTED {
        return text.to_string();
    }
    let enough = |s: &str| s.chars().count() >= MAX_SUGGESTED / 2;
    // One more character: the limit may fall exactly at the end of a word.
    let mut short: String = text.chars().take(MAX_SUGGESTED + 1).collect();
    match short.rfind(char::is_whitespace) {
        Some(at) if enough(&short[..at]) => short.truncate(at),
        _ => {
            short.pop();
        }
    }
    for (open, close) in [('(', ')'), ('[', ']')] {
        if let Some(at) = short.rfind(open) {
            if !short[at..].contains(close) && enough(&short[..at]) {
                short.truncate(at);
            }
        }
    }
    short.trim_end_matches(SEPARATORS).to_string()
}

/// yt-dlp's stand-in for a title it couldn't find: "youtube video #<id>".
pub fn is_placeholder(title: &str, id: &str) -> bool {
    let name = title.strip_suffix(id).and_then(|t| t.strip_suffix(" video #"));
    name.is_some_and(|n| !n.is_empty() && !n.contains(char::is_whitespace))
}

/// yt-dlp numbers the videos of one post on X: "Title #2". Gives each the
/// name on the row (or the title's, if that's empty) with its own number.
/// None for titles without one.
pub fn part_of_post(title: &str, index: u64, name: &str) -> Option<String> {
    let title = title.strip_suffix(&format!(" #{index}"))?;
    let name = match name.rsplit_once(" #") {
        // The name came from the first video's title.
        Some((start, number)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => start,
        _ => name,
    };
    let name = if name.is_empty() { suggest(title) } else { name.to_string() };
    Some(format!("{name} #{index}"))
}

/// A short file name for a video's title. "" only for an empty title.
pub fn suggest(title: &str) -> String {
    let text = without_emoji(&one_line(title));
    let text = COUNTS.replace(&text, "");
    let text = HASHTAG.replace_all(&text, "$1");
    let text = BRACKETS.replace_all(&text, |c: &Captures| {
        let inside = c.iter().skip(1).flatten().next().map_or("", |m| m.as_str());
        if is_noise(inside) { String::new() } else { c[0].to_string() }
    });
    let mut text = one_line(&text);
    loop {
        text = DOUBLE_SEPARATOR.replace_all(&text, "$1$2").trim_matches(SEPARATORS).to_string();
        let shorter = match LAST_PART.captures(&text) {
            Some(c) if is_noise_ending(&c[2], &c[3]) => c[1].to_string(),
            _ => break,
        };
        text = shorter;
    }
    let name = safe(&shorten(&text));
    // A title of only hashtags or emoji: better those than nothing.
    if name.is_empty() { safe(title) } else { name }
}

/// Any text as a file name: nothing Windows refuses, and not too long.
/// `fixName` in queue.js does the same for the characters while typing.
pub fn safe(text: &str) -> String {
    let text = one_line(text);
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // "Dune: Part Two" -> "Dune - Part Two", "12:30" -> "12-30"
            ':' => match chars.peek() {
                Some(' ') if !out.ends_with(' ') => out.push_str(" -"),
                Some(_) => out.push('-'),
                None => {}
            },
            '/' | '\\' | '|' => out.push('-'),
            '"' => out.push('\''),
            '<' | '>' | '?' | '*' => {}
            c if c.is_control() || is_invisible(c) => {}
            c => out.push(c),
        }
    }
    let name = cut(&one_line(&out), MAX_NAME);
    // Windows drops dots and spaces at the end by itself.
    let name = name.trim_end_matches(['.', ' ']);
    if is_reserved(name) { format!("_{name}") } else { name.to_string() }
}

/// CON, COM1 and so on mean devices, with any extension.
fn is_reserved(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p: &str| base.strip_prefix(p).is_some_and(|n| n.len() == 1 && n != "0" && n.as_bytes()[0].is_ascii_digit());
    ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str()) || numbered("COM") || numbered("LPT")
}

/// A name typed by the user, who may have added the extension.
pub fn typed(text: &str) -> String {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let extension = [".mp4", ".mkv", ".mp3", ".m4a"].into_iter().find(|e| lower.ends_with(e));
    safe(&text[..text.len() - extension.map_or(0, str::len)])
}

/// "03 - Title" for the third of a playlist.
pub fn numbered(index: u64, count: u64, name: &str) -> String {
    let width = count.to_string().len().max(2);
    format!("{index:0width$} - {name}")
}

/// Shorten a name so that the whole path stays within what programs accept.
pub fn fit(name: &str, dir: &Path, longest_suffix: usize) -> String {
    let dir_len = dir.to_string_lossy().encode_utf16().count();
    let room = MAX_PATH.saturating_sub(dir_len + 1 + longest_suffix + " (99)".len());
    cut(name, room.clamp(20, MAX_NAME)).trim_end_matches(['.', ' ']).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions() {
        for (title, want) in [
            ("Me at the zoo", "Me at the zoo"),
            ("Rick Astley - Never Gonna Give You Up (Official Video) (4K Remaster)", "Rick Astley - Never Gonna Give You Up"),
            ("Artist – Song [Official Music Video] | HD 1080p", "Artist – Song"),
            ("Song | Official Lyric Video", "Song"),
            ("Song | (Official Video) | Band", "Song - Band"),
            ("1.2M views · 34K reactions | Puppy meets duck! 😍🐶 | The Dodo", "Puppy meets duck! - The Dodo"),
            ("You won't believe this 👨‍👩‍👧 #shorts #viral2024", "You won't believe this"),
            ("Dune: Part Two | Trailer", "Dune - Part Two - Trailer"),
            // Kept, because it says something.
            ("Song (Live at Wembley) (Acoustic)", "Song (Live at Wembley) (Acoustic)"),
            ("The #1 mistake in C# (2024)", "The #1 mistake in C# (2024)"),
            ("Sony - Audio", "Sony - Audio"),
            ("My video", "My video"),
            ("Físeán: an Ghaeilge", "Físeán - an Ghaeilge"),
            // Nothing but noise: fall back to the title itself.
            ("#fyp #viral", "#fyp #viral"),
            ("(Official Video)", "(Official Video)"),
            ("😍", "😍"),
            ("", ""),
        ] {
            assert_eq!(suggest(title), want, "{title}");
        }
    }

    #[test]
    fn stand_in_titles() {
        assert!(is_placeholder("youtube video #aaaaaaaaaaa", "aaaaaaaaaaa") && is_placeholder("RumbleEmbed video #v1", "v1"));
        assert!(!is_placeholder("YouTube video #1 of my series", "a") && !is_placeholder("My YouTube video #3", "3"));
        assert!(!is_placeholder("Funny video #3", "x7") && !is_placeholder("", ""));
    }

    #[test]
    fn several_videos_in_one_post() {
        assert_eq!(part_of_post("Ann - Look #2", 2, "").as_deref(), Some("Ann - Look #2"));
        assert_eq!(part_of_post("Ann - Look #2", 2, "Ann - Look #1").as_deref(), Some("Ann - Look #2"));
        assert_eq!(part_of_post("Ann - Look #2", 2, "Holiday").as_deref(), Some("Holiday #2"));
        assert_eq!(part_of_post("Ann - Look", 2, "Holiday"), None);
        let long = format!("{} #2", "word ".repeat(30).trim());
        assert!(part_of_post(&long, 2, "").unwrap().ends_with("word #2"), "the number survives shortening");
    }

    #[test]
    fn long_titles_are_cut_at_a_word() {
        let long = "How we rebuilt a hundred year old wooden boat in our back garden without any experience at all, part one";
        let name = suggest(long);
        assert_eq!(name, "How we rebuilt a hundred year old wooden boat in our back garden without any");
        let bracket = "A rather long title that goes on for a while and then has a note (which would be cut in half)";
        assert_eq!(suggest(bracket), "A rather long title that goes on for a while and then has a note");
        assert_eq!(suggest(&"語".repeat(100)).chars().count(), MAX_SUGGESTED);
    }

    #[test]
    fn safe_names() {
        for (text, want) in [
            (r#"a/b\c|d"e"<f>?*"#, "a-b-c-d'e'f"),
            ("12:30 : note:", "12-30 - note"),
            (" dots... ", "dots"),
            ("tab\tand\nline", "tab and line"),
            ("con", "_con"),
            ("COM1.tar", "_COM1.tar"),
            ("Console", "Console"),
            ("com10", "com10"),
            ("?", ""),
            ("\u{202E}abc", "abc"),
        ] {
            assert_eq!(safe(text), want, "{text}");
        }
        assert_eq!(safe(&"x".repeat(400)).len(), MAX_NAME);
        assert_eq!(typed(" Holiday.MP4 "), "Holiday");
        assert_eq!(typed("Version 2.0"), "Version 2.0");
    }

    #[test]
    fn numbers_and_path_length() {
        assert_eq!(numbered(3, 12, "T"), "03 - T");
        assert_eq!(numbered(3, 120, "T"), "003 - T");
        let dir = format!(r"D:\{}", "d".repeat(150));
        let name = fit(&"x".repeat(150), Path::new(&dir), 4);
        assert!(dir.len() + 1 + name.len() + 4 <= MAX_PATH && name.len() > 80);
        assert_eq!(fit("short", Path::new(&dir), 4), "short");
    }
}
