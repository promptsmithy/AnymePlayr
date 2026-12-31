//! Songs and other audio files a page plays or links to: what to call them.
//! Titles and covers come from the page, so they are untrusted input.

use serde::{Deserialize, Serialize};
use url::Url;

use crate::download::safe_name;

/// File types that are plain audio files, playable by themselves.
pub const EXTENSIONS: [&str; 6] = ["mp3", "m4a", "ogg", "opus", "wav", "flac"];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Address of the cover picture.
    pub cover: Option<String>,
}

/// The extension of an audio file's address.
pub fn extension(url: &Url) -> Option<&'static str> {
    let (_, ext) = url.path().rsplit_once('.')?;
    EXTENSIONS.into_iter().find(|e| ext.eq_ignore_ascii_case(e))
}

/// One line of at most 200 characters.
fn line(s: &str) -> String {
    let words: Vec<&str> = s
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    let cut: String = words.join(" ").chars().take(200).collect();
    cut.trim_end().to_owned()
}

/// "https://x.example/My%20Song_01.mp3" → "My Song 01"
fn from_address(url: &Url) -> String {
    let name = url.path().rsplit('/').next().unwrap_or("");
    let name = name.rsplit_once('.').map_or(name, |(n, _)| n);
    // Percent-decoding by way of the query parser, which also turns + into a space.
    let decoded = url::form_urlencoded::parse(format!("n={}", name.replace('&', "%26")).as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    line(&decoded.replace('_', " "))
}

impl Song {
    /// Safe to keep and show; the title is never empty.
    pub fn cleaned(&self, url: &Url) -> Song {
        let title = [line(&self.title), from_address(url)]
            .into_iter()
            .find(|t| !t.is_empty());
        let cover = self.cover.as_deref().filter(|c| c.len() <= 4096);
        let cover = cover
            .and_then(|c| Url::parse(c).ok())
            .filter(crate::netguard::is_public_http);
        Song {
            title: title.unwrap_or_else(|| "Audio".into()),
            artist: line(&self.artist),
            album: line(&self.album),
            cover: cover.map(String::from),
        }
    }

    /// The same for the same song from any site.
    pub fn key(&self) -> String {
        format!(
            "song/{}/{}",
            self.artist.to_lowercase(),
            self.title.to_lowercase()
        )
    }

    /// File name without extension.
    pub fn file_name(&self) -> String {
        if self.artist.is_empty() {
            safe_name(&self.title)
        } else {
            safe_name(&format!("{} - {}", self.artist, self.title))
        }
    }
}

/// What kind of picture this is: its extension and content type.
pub fn picture(data: &[u8]) -> Option<(&'static str, &'static str)> {
    match data {
        [0xff, 0xd8, 0xff, ..] => Some(("jpg", "image/jpeg")),
        [0x89, b'P', b'N', b'G', ..] => Some(("png", "image/png")),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(("webp", "image/webp")),
        _ => None,
    }
}

/// The content type to serve a saved audio file with.
pub fn content_type(ext: &str) -> &'static str {
    match ext {
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn title_from_the_page_or_the_address() {
        let u = url("https://cdn.example/a/My%20Song_01+%26%20More.mp3?sig=1");
        assert_eq!(Song::default().cleaned(&u).title, "My Song 01 & More");
        let s = Song {
            title: " A\n\tB ".into(),
            ..Song::default()
        };
        assert_eq!(s.cleaned(&u).title, "A B");
        assert_eq!(
            Song::default()
                .cleaned(&url("https://x.example/.mp3"))
                .title,
            "Audio"
        );
    }

    #[test]
    fn hostile_details() {
        let u = url("https://cdn.example/x.mp3");
        let s = Song {
            title: "../../etc/passwd".into(),
            artist: "a".repeat(5000),
            cover: Some("http://127.0.0.1/admin".into()),
            ..Song::default()
        }
        .cleaned(&u);
        assert_eq!(s.cover, None);
        assert_eq!(s.artist.len(), 200);
        assert!(!s.file_name().contains('/'));
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "nonsense"] {
            let s = Song {
                cover: Some(bad.into()),
                ..Song::default()
            };
            assert_eq!(s.cleaned(&u).cover, None);
        }
    }

    #[test]
    fn same_song_same_key() {
        let song = |artist: &str, title: &str| Song {
            title: title.into(),
            artist: artist.into(),
            ..Song::default()
        };
        assert_eq!(song("Band", "Tune").key(), song("BAND", "tune").key());
        assert_ne!(song("Band", "Tune").key(), song("Other", "Tune").key());
        assert_eq!(song("Band", "Tune").file_name(), "Band - Tune");
        assert_eq!(song("", "Tune").file_name(), "Tune");
    }

    #[test]
    fn pictures_and_types() {
        assert_eq!(picture(b"\xff\xd8\xff\xe0..").unwrap().0, "jpg");
        assert_eq!(picture(b"RIFF\0\0\0\0WEBPVP8 ").unwrap().0, "webp");
        assert_eq!(picture(b"<svg onload=x>"), None);
        assert_eq!(extension(&url("https://x.example/a.MP3?x=1")), Some("mp3"));
        assert_eq!(extension(&url("https://x.example/a.aac")), None);
    }
}
