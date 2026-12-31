//! Classifying URLs seen on a page into video streams, subtitles or noise.
//!
//! Used by the stream sniffer. Classification is by path
//! extension first and by response content-type when one is known.

use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamKind {
    /// HLS playlist (`.m3u8`).
    Hls,
    /// DASH manifest (`.mpd`).
    Dash,
    /// A single file the `<video>` element can play directly.
    Progressive,
    /// A subtitle track.
    Subtitle,
    /// A plain audio file: offered as a song to download, not as a video.
    Audio,
}

/// WebVTT is also used for the little pictures above a seek bar. Those files
/// are not subtitles.
fn is_thumbnails(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    ["storyboard", "thumb", "sprite"]
        .iter()
        .any(|w| name.contains(w))
}

/// Classify a URL, optionally using the response `Content-Type`.
/// Returns `None` for anything that is not a stream or subtitle.
pub fn classify(url: &str, content_type: Option<&str>) -> Option<StreamKind> {
    let parsed = Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    // A few seconds of an HLS or DASH stream, whatever type the server gives it.
    let path = parsed.path().to_ascii_lowercase();
    if [".m4s", ".m4f", ".cmfv", ".cmfa"]
        .iter()
        .any(|e| path.ends_with(e))
    {
        return None;
    }
    kind_of(&parsed, content_type)
        .filter(|k| *k != StreamKind::Subtitle || !is_thumbnails(parsed.path()))
}

fn kind_of(url: &Url, content_type: Option<&str>) -> Option<StreamKind> {
    if let Some(ct) = content_type {
        let ct = ct
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let by_type = match ct.as_str() {
            "application/vnd.apple.mpegurl" | "application/x-mpegurl" | "audio/mpegurl" => {
                Some(StreamKind::Hls)
            }
            "application/dash+xml" => Some(StreamKind::Dash),
            "video/mp4" | "video/webm" | "video/x-matroska" => Some(StreamKind::Progressive),
            "text/vtt" | "application/x-subrip" | "text/x-ssa" => Some(StreamKind::Subtitle),
            _ => None,
        };
        if by_type.is_some() {
            return by_type;
        }
    }

    let path = url.path().to_ascii_lowercase();
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "m3u8" => Some(StreamKind::Hls),
        "mpd" => Some(StreamKind::Dash),
        "mp4" | "m4v" | "webm" | "mkv" | "mov" => Some(StreamKind::Progressive),
        "vtt" | "srt" | "ass" | "ssa" => Some(StreamKind::Subtitle),
        // By address only: an audio type alone is often a piece of a stream.
        e if crate::song::EXTENSIONS.contains(&e) => Some(StreamKind::Audio),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_of_a_stream_are_not_videos() {
        let piece = "https://cdn.example/v1/chunk/abc/0.m4s?sig=1";
        assert_eq!(classify(piece, Some("video/mp4")), None);
    }

    #[test]
    fn audio_files_by_address_only() {
        let audio = |u, ct| classify(u, ct) == Some(StreamKind::Audio);
        assert!(audio("https://x.example/a.mp3?b=1", Some("audio/mpeg")));
        assert!(audio("https://x.example/a.M4A", None));
        assert!(!audio("https://x.example/part?id=3", Some("audio/mp4")));
        assert!(!audio("https://x.example/live.aac", None));
    }

    #[test]
    fn seek_bar_pictures_are_not_subtitles() {
        for (url, ct) in [
            ("https://image.example/x/storyboard.vtt?format=webp", None),
            ("https://cdn.example/x/thumbnails.vtt", Some("text/vtt")),
            ("https://cdn.example/x/sprite-en.vtt", None),
        ] {
            assert_eq!(classify(url, ct), None, "{url}");
        }
        // Only the file's own name counts.
        assert_eq!(
            classify("https://cdn.example/thumbs/en.vtt", None),
            Some(StreamKind::Subtitle)
        );
    }

    #[test]
    fn by_extension() {
        assert_eq!(
            classify("https://cdn.example/x/master.m3u8?t=1", None),
            Some(StreamKind::Hls)
        );
        assert_eq!(
            classify("https://cdn.example/a.MPD", None),
            Some(StreamKind::Dash)
        );
        assert_eq!(
            classify("https://cdn.example/ep1.mp4", None),
            Some(StreamKind::Progressive)
        );
        assert_eq!(
            classify("https://cdn.example/en.vtt", None),
            Some(StreamKind::Subtitle)
        );
    }

    #[test]
    fn by_content_type_beats_missing_extension() {
        assert_eq!(
            classify(
                "https://cdn.example/playlist?id=9",
                Some("application/vnd.apple.mpegURL; charset=utf-8")
            ),
            Some(StreamKind::Hls)
        );
    }

    #[test]
    fn noise_is_ignored() {
        assert_eq!(classify("https://cdn.example/seg-001.ts", None), None);
        assert_eq!(classify("https://cdn.example/app.js", None), None);
        assert_eq!(classify("blob:https://example.com/abc", None), None);
        assert_eq!(classify("not a url", None), None);
    }
}
