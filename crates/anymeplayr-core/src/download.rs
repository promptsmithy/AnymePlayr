//! Planning downloads: which pieces make up a video, what the files are
//! called, and the playlists that play a downloaded HLS video again.
//!
//! Every track (video, separate audio, subtitles inside the stream) becomes
//! one file: its pieces in order, decrypted. `lens` records the size of each
//! finished piece, which is all that's needed to resume and to play.

use serde::{Deserialize, Serialize};
use url::Url;

use crate::netguard::is_public_http;

const MAX_PIECES: usize = 50_000;
const MAX_SUBTITLE_TRACKS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    Video,
    Audio,
    Subtitles,
}

/// AES-128 (plain HLS encryption, not DRM).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub url: String,
    pub iv: [u8; 16],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub url: String,
    /// First and last byte, if only a part of `url` is meant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<(u64, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Key>,
    /// Seconds.
    #[serde(default)]
    pub duration: f64,
    /// Setup data for the pieces after it (`EXT-X-MAP`), not video itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub init: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub discontinuity: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub kind: TrackKind,
    pub name: String,
    pub language: String,
    /// File extension.
    pub ext: String,
    pub pieces: Vec<Piece>,
    /// Sizes of the pieces finished so far, in order.
    #[serde(default)]
    pub lens: Vec<u64>,
}

impl Track {
    pub fn new(kind: TrackKind, name: &str, language: &str, pieces: Vec<Piece>) -> Self {
        let ext = match kind {
            TrackKind::Subtitles => "vtt",
            _ if pieces.iter().any(|p| p.init) => "mp4",
            TrackKind::Audio if pieces.first().is_some_and(|p| p.url.contains(".aac")) => "aac",
            _ => "ts",
        };
        Self {
            kind,
            name: name.into(),
            language: language.into(),
            ext: ext.into(),
            pieces,
            lens: Vec::new(),
        }
    }

    pub fn bytes(&self) -> u64 {
        self.lens.iter().sum()
    }

    /// Continue `old` with this plan's fresh addresses, if both describe the
    /// same pieces. Returns false (and changes nothing) if they don't.
    pub fn continue_from(&mut self, old: &Track) -> bool {
        let same = self.kind == old.kind
            && self.name == old.name
            && self.ext == old.ext
            && self.pieces.len() == old.pieces.len()
            && self.pieces.iter().zip(&old.pieces).all(|(a, b)| {
                (a.duration - b.duration).abs() < 0.001 && a.range == b.range && a.init == b.init
            });
        if same {
            self.lens = old.lens.clone();
        }
        same
    }

    /// The playlist that plays the finished file; `piece_url(offset, len)`
    /// gives the address of a part of it.
    pub fn local_playlist(&self, piece_url: impl Fn(u64, u64) -> String) -> String {
        let longest = self.pieces.iter().map(|p| p.duration).fold(1.0, f64::max);
        let mut out = format!(
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:{}\n",
            longest.ceil() as u64
        );
        let mut offset = 0;
        for (p, &len) in self.pieces.iter().zip(&self.lens) {
            if p.discontinuity {
                out.push_str("#EXT-X-DISCONTINUITY\n");
            }
            let url = piece_url(offset, len);
            if p.init {
                out.push_str(&format!("#EXT-X-MAP:URI=\"{url}\"\n"));
            } else {
                out.push_str(&format!("#EXTINF:{:.5},\n{url}\n", p.duration));
            }
            offset += len;
        }
        out.push_str("#EXT-X-ENDLIST\n");
        out
    }
}

/// The master playlist for a downloaded video with several tracks;
/// `track_url(i)` gives the address of track `i`'s playlist.
pub fn local_master(tracks: &[Track], track_url: impl Fn(usize) -> String) -> String {
    let clean = |s: &str| s.replace(['"', '\n', '\r'], "");
    let mut out = String::from("#EXTM3U\n");
    let mut stream = String::from("#EXT-X-STREAM-INF:BANDWIDTH=1000000");
    for (i, t) in tracks.iter().enumerate() {
        let (kind, group, default) = match t.kind {
            TrackKind::Video => continue,
            TrackKind::Audio => ("AUDIO", "a", "YES"),
            TrackKind::Subtitles => ("SUBTITLES", "s", "NO"),
        };
        out.push_str(&format!(
            "#EXT-X-MEDIA:TYPE={kind},GROUP-ID=\"{group}\",NAME=\"{}\",LANGUAGE=\"{}\",DEFAULT={default},AUTOSELECT=YES,URI=\"{}\"\n",
            clean(&t.name),
            clean(&t.language),
            track_url(i)
        ));
        let attr = format!(",{kind}=\"{group}\"");
        if !stream.contains(&attr) {
            stream.push_str(&attr);
        }
    }
    let video = tracks
        .iter()
        .position(|t| t.kind == TrackKind::Video)
        .unwrap_or(0);
    out.push_str(&format!("{stream}\n{}\n", track_url(video)));
    out
}

/// Attributes of an HLS tag: `A=1,B="x,y"`.
fn attributes(line: &str) -> Vec<(&str, &str)> {
    let mut rest = line.split_once(':').map_or("", |(_, r)| r);
    let mut out = Vec::new();
    while let Some((name, r)) = rest.split_once('=') {
        let (value, r) = match r.strip_prefix('"') {
            Some(q) => {
                let (v, after) = q.split_once('"').unwrap_or((q, ""));
                (v, after.strip_prefix(',').unwrap_or(after))
            }
            None => r.split_once(',').unwrap_or((r, "")),
        };
        out.push((name.trim(), value));
        rest = r;
    }
    out
}

fn attr<'a>(attrs: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

fn public(base: &Url, uri: &str) -> Result<String, String> {
    base.join(uri)
        .ok()
        .filter(is_public_http)
        .map(String::from)
        .ok_or_else(|| "The video's playlist has an address AnymePlayr won't open.".into())
}

/// `n[@o]` of a byte range tag; without `@o` it starts at `next`.
fn byte_range(value: &str, next: u64) -> Option<(u64, u64)> {
    let (n, o) = match value.split_once('@') {
        Some((n, o)) => (n, o.trim().parse().ok()?),
        None => (value, next),
    };
    let n: u64 = n.trim().parse().ok()?;
    Some((o, o.checked_add(n.checked_sub(1)?)?))
}

fn parse_iv(hex: &str) -> Option<[u8; 16]> {
    let hex = hex.strip_prefix("0x").or(hex.strip_prefix("0X"))?;
    (hex.len() <= 32 && !hex.is_empty())
        .then(|| u128::from_str_radix(hex, 16).ok())
        .flatten()
        .map(u128::to_be_bytes)
}

/// The pieces of an HLS media playlist. Refuses DRM and live streams.
pub fn media_pieces(body: &str, base: &Url) -> Result<Vec<Piece>, String> {
    if !body.contains("#EXT-X-ENDLIST") {
        return Err("This is a live stream. AnymePlayr can only download finished videos.".into());
    }
    let mut pieces: Vec<Piece> = Vec::new();
    let mut sequence: u128 = 0;
    // Key address and explicit IV.
    let mut key: Option<(String, Option<[u8; 16]>)> = None;
    let mut duration = 0.0;
    let mut discontinuity = false;
    let mut range: Option<String> = None;
    let mut next_byte = 0;
    let with_iv = |key: &Option<(String, Option<[u8; 16]>)>, sequence: u128| {
        key.as_ref().map(|(url, iv)| Key {
            url: url.clone(),
            iv: iv.unwrap_or(sequence.to_be_bytes()),
        })
    };
    let bad_range = || "The video's playlist has a broken byte range.".to_string();
    for line in body.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("#EXTINF:") {
            duration = v
                .split(',')
                .next()
                .and_then(|d| d.trim().parse::<f64>().ok())
                .filter(|d| d.is_finite() && *d >= 0.0)
                .unwrap_or(0.0);
        } else if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            sequence = v.trim().parse::<u64>().unwrap_or(0).into();
        } else if line == "#EXT-X-DISCONTINUITY" {
            discontinuity = true;
        } else if let Some(v) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            range = Some(v.to_owned());
        } else if line.starts_with("#EXT-X-KEY:") {
            let a = attributes(line);
            let plain = attr(&a, "KEYFORMAT").is_none_or(|f| f == "identity");
            key = match attr(&a, "METHOD") {
                Some("NONE") => None,
                Some("AES-128") if plain => Some((
                    public(base, attr(&a, "URI").unwrap_or(""))?,
                    attr(&a, "IV").and_then(parse_iv),
                )),
                _ => return Err("This video is protected (DRM), so it can't be downloaded.".into()),
            };
        } else if line.starts_with("#EXT-X-MAP:") {
            let a = attributes(line);
            pieces.push(Piece {
                url: public(base, attr(&a, "URI").unwrap_or(""))?,
                range: match attr(&a, "BYTERANGE") {
                    Some(r) => Some(byte_range(r, 0).ok_or_else(bad_range)?),
                    None => None,
                },
                key: with_iv(&key, sequence),
                duration: 0.0,
                init: true,
                discontinuity: std::mem::take(&mut discontinuity),
            });
        } else if !line.is_empty() && !line.starts_with('#') {
            let range = match range.take() {
                Some(r) => Some(byte_range(&r, next_byte).ok_or_else(bad_range)?),
                None => None,
            };
            next_byte = range.map_or(0, |(_, end)| end + 1);
            pieces.push(Piece {
                url: public(base, line)?,
                range,
                key: with_iv(&key, sequence),
                duration: std::mem::take(&mut duration),
                init: false,
                discontinuity: std::mem::take(&mut discontinuity),
            });
            sequence += 1;
        }
        if pieces.len() > MAX_PIECES {
            return Err("This video is too long to download.".into());
        }
    }
    if !pieces.iter().any(|p| !p.init) {
        return Err("The video's playlist is empty.".into());
    }
    Ok(pieces)
}

/// A single file split into pieces of `size` bytes.
pub fn file_pieces(url: &Url, total: u64, size: u64) -> Vec<Piece> {
    (0..total.div_ceil(size))
        .map(|i| Piece {
            url: url.to_string(),
            range: Some((i * size, ((i + 1) * size).min(total) - 1)),
            key: None,
            duration: 0.0,
            init: false,
            discontinuity: false,
        })
        .collect()
}

/// A media playlist to fetch, chosen from a master playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendition {
    pub kind: TrackKind,
    pub name: String,
    pub language: String,
    pub url: String,
}

/// What to download from a master playlist.
#[derive(Debug, PartialEq, Eq)]
pub struct Choice {
    pub height: Option<u32>,
    /// The video first, then separate audio and subtitles.
    pub renditions: Vec<Rendition>,
}

/// Choose the video of the wanted height (else the best one), its default
/// audio and its subtitles. `None` if this isn't a master playlist.
pub fn choose(body: &str, base: &Url, height: Option<u32>) -> Option<Result<Choice, String>> {
    if !body.contains("#EXT-X-STREAM-INF") {
        return None;
    }
    let mut variants = Vec::new();
    let mut media = Vec::new();
    let mut pending = None;
    for line in body.lines().map(str::trim) {
        if line.starts_with("#EXT-X-STREAM-INF:") {
            pending = Some(attributes(line));
        } else if line.starts_with("#EXT-X-MEDIA:") {
            media.push(attributes(line));
        } else if !line.is_empty()
            && !line.starts_with('#')
            && let Some(a) = pending.take()
        {
            let h: Option<u32> = attr(&a, "RESOLUTION")
                .and_then(|r| r.split_once(['x', 'X']))
                .and_then(|(_, h)| h.parse().ok());
            let bandwidth: u64 = attr(&a, "BANDWIDTH")
                .and_then(|b| b.parse().ok())
                .unwrap_or(0);
            variants.push((h, bandwidth, line, a));
        }
    }
    let best = variants.iter().max_by_key(|(h, bandwidth, ..)| {
        (height.is_some() && *h == height, h.unwrap_or(0), *bandwidth)
    });
    let Some((h, _, uri, attrs)) = best else {
        return Some(Err("The video's playlist is empty.".into()));
    };
    let of = |kind: &str, group: &str| -> Vec<&Vec<(&str, &str)>> {
        let Some(id) = attr(attrs, group) else {
            return Vec::new();
        };
        media
            .iter()
            .filter(|m| {
                attr(m, "TYPE") == Some(kind)
                    && attr(m, "GROUP-ID") == Some(id)
                    && attr(m, "URI").is_some()
            })
            .collect()
    };
    let rendition = |kind, m: &Vec<(&str, &str)>| -> Result<Rendition, String> {
        Ok(Rendition {
            kind,
            name: attr(m, "NAME").unwrap_or("").chars().take(80).collect(),
            language: attr(m, "LANGUAGE").unwrap_or("").chars().take(20).collect(),
            url: public(base, attr(m, "URI").unwrap_or(""))?,
        })
    };
    let choose = || {
        let mut renditions = vec![Rendition {
            kind: TrackKind::Video,
            name: String::new(),
            language: String::new(),
            url: public(base, uri)?,
        }];
        let audio = of("AUDIO", "AUDIO");
        let default = audio.iter().find(|m| attr(m, "DEFAULT") == Some("YES"));
        if let Some(m) = default.or(audio.first()) {
            renditions.push(rendition(TrackKind::Audio, m)?);
        }
        for m in of("SUBTITLES", "SUBTITLES")
            .into_iter()
            .take(MAX_SUBTITLE_TRACKS)
        {
            renditions.push(rendition(TrackKind::Subtitles, m)?);
        }
        Ok(Choice {
            height: *h,
            renditions,
        })
    };
    Some(choose())
}

/// Decrypt an AES-128-CBC piece.
pub fn decrypt(mut data: Vec<u8>, key: &[u8], iv: &[u8; 16]) -> Result<Vec<u8>, String> {
    use aes::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
    let bad = || "A piece of the video couldn't be decrypted.".to_string();
    let len = cbc::Decryptor::<aes::Aes128>::new_from_slices(key, iv)
        .map_err(|_| bad())?
        .decrypt_padded::<Pkcs7>(&mut data)
        .map_err(|_| bad())?
        .len();
    data.truncate(len);
    Ok(data)
}

/// Lower-case words without punctuation or accents.
fn words(s: &str) -> Vec<String> {
    let plain: String = s
        .to_lowercase()
        .chars()
        .filter(|c| !"'’‘`´".contains(*c)) // journey's = journeys
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
            'è' | 'é' | 'ê' | 'ë' | 'ē' => 'e',
            'ì' | 'í' | 'î' | 'ï' | 'ī' => 'i',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' => 'o',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' => 'u',
            c => c,
        })
        .collect();
    plain
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The same for the same show, however a site writes its name: no matter the
/// case, punctuation, "(Dub)", or "2nd Season" / "S2" / "Season 2". Seasons
/// and years stay apart: they're different shows with their own episode 1.
pub fn show_key(show: &str) -> String {
    const NOISE: [&str; 12] = [
        "sub",
        "subbed",
        "subs",
        "dub",
        "dubbed",
        "english",
        "eng",
        "tv",
        "hd",
        "uncensored",
        "uncut",
        "online",
    ];
    let mut w = words(show);
    while w.len() > 1 && NOISE.contains(&w[w.len() - 1].as_str()) {
        w.pop();
    }
    let digits = |s: &str| s.parse::<u32>().ok();
    let ordinal = |s: &str| {
        ["st", "nd", "rd", "th"]
            .iter()
            .find_map(|e| s.strip_suffix(e))
            .and_then(digits)
    };
    let n = w.len();
    let season = match w.as_slice() {
        [_, .., a, b] if a == "season" => digits(b).map(|s| (s, n - 2)),
        [_, .., a, b] if b == "season" => ordinal(a).map(|s| (s, n - 2)),
        [_, .., a] => a.strip_prefix('s').and_then(digits).map(|s| (s, n - 1)),
        _ => None,
    };
    if let Some((season, at)) = season {
        w.truncate(at);
        if season != 1 {
            w.push(format!("season {season}"));
        }
    }
    w.join(" ")
}

/// The same for the same episode, whatever site it came from.
pub fn episode_key(show: &str, number: Option<u32>, name: Option<&str>) -> String {
    match number {
        Some(n) => format!("{}|{n}", show_key(show)),
        None => format!("{}|{}", show_key(show), words(name.unwrap_or("")).join(" ")),
    }
}

/// `name` as a file or folder name that works on every system.
pub fn safe_name(name: &str) -> String {
    const MAX_BYTES: usize = 120;
    let mut out = String::new();
    for word in name
        .split(|c: char| c.is_whitespace() || c.is_control() || "/\\:*?\"<>|".contains(c))
        .filter(|w| !w.is_empty())
    {
        let space = usize::from(!out.is_empty());
        if out.len() + space + word.len() > MAX_BYTES {
            if out.is_empty() {
                out.extend(word.chars().take(MAX_BYTES / 4));
            }
            break;
        }
        if space == 1 {
            out.push(' ');
        }
        out.push_str(word);
    }
    let out = out.trim_matches(['.', ' ']);
    // Windows device names can't be files.
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    match out {
        "" => "Video".into(),
        _ if reserved => format!("{out}_"),
        _ => out.into(),
    }
}

/// Folder and file name (without extension) of an episode.
pub fn file_names(show: &str, number: Option<u32>, name: Option<&str>) -> (String, String) {
    let file = match (number, name.filter(|n| !n.trim().is_empty())) {
        (Some(n), Some(name)) => format!("Episode {n} - {name}"),
        (Some(n), None) => format!("Episode {n}"),
        (None, Some(name)) => name.to_owned(),
        (None, None) => show.to_owned(),
    };
    (safe_name(show), safe_name(&file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://cdn.example/v/720p/index.m3u8").unwrap()
    }

    #[test]
    fn same_show_on_other_sites() {
        for same in [
            "ONE PIECE",
            "One-Piece",
            "One Piece (Dub)",
            "one piece English Subbed",
            "One Piece TV",
            "One Piece Season 1",
        ] {
            assert_eq!(show_key(same), "one piece", "{same}");
        }
        assert_eq!(
            show_key("Frieren: Beyond Journey’s End"),
            show_key("Frieren - Beyond Journeys End")
        );
        assert_eq!(show_key("Pokémon"), show_key("Pokemon"));
        for s2 in [
            "Dr. Stone Season 2",
            "Dr. STONE 2nd Season",
            "Dr Stone S2 (Dub)",
        ] {
            assert_eq!(show_key(s2), "dr stone season 2", "{s2}");
        }
        // Different shows stay apart.
        assert_ne!(show_key("Dr. Stone"), show_key("Dr. Stone Season 2"));
        assert_ne!(
            show_key("Hunter x Hunter (2011)"),
            show_key("Hunter x Hunter (1999)")
        );
        assert_ne!(show_key("Naruto"), show_key("Naruto Shippuden"));
        assert_ne!(show_key("Mob Psycho 100"), show_key("Mob Psycho"));
        // Names made of such words only.
        assert_eq!(show_key("Dub"), "dub");
        assert_eq!(show_key("Season 2"), "season 2");
        assert_eq!(show_key("進撃の巨人"), "進撃の巨人");
    }

    #[test]
    fn plans_encrypted_pieces() {
        let p = media_pieces(
            "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:7\n#EXT-X-KEY:METHOD=AES-128,URI=\"k,1\"\n#EXTINF:4.5,\na.ts\n\
             #EXT-X-KEY:METHOD=AES-128,URI=\"k2\",IV=0x0f\n#EXTINF:4,\nb.ts\n\
             #EXT-X-KEY:METHOD=NONE\n#EXT-X-DISCONTINUITY\n#EXTINF:2,\nc.ts\n#EXT-X-ENDLIST\n",
            &base(),
        )
        .unwrap();
        assert_eq!(p.len(), 3);
        let k = p[0].key.as_ref().unwrap();
        assert_eq!(k.url, "https://cdn.example/v/720p/k,1");
        assert_eq!(k.iv[15], 7); // the sequence number
        assert_eq!(p[1].key.as_ref().unwrap().iv[15], 15);
        assert!(p[2].key.is_none() && p[2].discontinuity);
        assert_eq!(p[0].duration, 4.5);
    }

    #[test]
    fn plans_byte_ranges() {
        let p = media_pieces(
            "#EXTM3U\n#EXT-X-MAP:URI=\"v.mp4\",BYTERANGE=\"100@0\"\n#EXTINF:4,\n#EXT-X-BYTERANGE:50@100\nv.mp4\n\
             #EXTINF:4,\n#EXT-X-BYTERANGE:25\nv.mp4\n#EXT-X-ENDLIST\n",
            &base(),
        )
        .unwrap();
        let ranges: Vec<_> = p.iter().map(|p| p.range.unwrap()).collect();
        assert_eq!(ranges, [(0, 99), (100, 149), (150, 174)]);
        assert!(p[0].init);
        assert_eq!(Track::new(TrackKind::Video, "", "", p).ext, "mp4");
    }

    #[test]
    fn refuses_drm_live_and_private_addresses() {
        let end = "#EXTINF:4,\na.ts\n#EXT-X-ENDLIST\n";
        for key in [
            "METHOD=SAMPLE-AES,URI=\"skd://x\"",
            "METHOD=SAMPLE-AES-CTR,URI=\"x\"",
            "METHOD=AES-128,URI=\"x\",KEYFORMAT=\"com.widevine\"",
        ] {
            let e = media_pieces(&format!("#EXTM3U\n#EXT-X-KEY:{key}\n{end}"), &base());
            assert!(e.unwrap_err().contains("DRM"), "{key}");
        }
        assert!(
            media_pieces("#EXTM3U\n#EXTINF:4,\na.ts\n", &base())
                .unwrap_err()
                .contains("live")
        );
        assert!(
            media_pieces(
                "#EXTM3U\n#EXTINF:4,\nhttp://127.0.0.1/a.ts\n#EXT-X-ENDLIST\n",
                &base()
            )
            .is_err()
        );
    }

    const MASTER: &str = "#EXTM3U\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Dub\",URI=\"dub.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Japanese\",LANGUAGE=\"ja\",DEFAULT=YES,URI=\"ja.m3u8\"\n\
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"s\",NAME=\"English\",URI=\"en.m3u8\"\n\
#EXT-X-STREAM-INF:BANDWIDTH=900,RESOLUTION=1280x720,CODECS=\"a,b\",AUDIO=\"a\",SUBTITLES=\"s\"\nlow.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=2000,RESOLUTION=1920x1080,AUDIO=\"a\"\nhigh.m3u8\n";

    #[test]
    fn chooses_quality_audio_and_subtitles() {
        let c = choose(MASTER, &base(), None).unwrap().unwrap();
        assert_eq!(c.height, Some(1080));
        assert!(c.renditions[0].url.ends_with("/high.m3u8"));
        assert_eq!(c.renditions[1].name, "Japanese");
        assert_eq!(c.renditions.len(), 2);
        let c = choose(MASTER, &base(), Some(720)).unwrap().unwrap();
        assert!(c.renditions[0].url.ends_with("/low.m3u8"));
        assert_eq!(c.renditions[2].kind, TrackKind::Subtitles);
        assert!(choose("#EXTM3U\n#EXTINF:1,\na.ts\n", &base(), None).is_none());
    }

    fn track(n: usize) -> Track {
        let list: String = (0..n).map(|i| format!("#EXTINF:4,\n{i}.ts\n")).collect();
        let list = format!("#EXTM3U\n{list}#EXT-X-ENDLIST\n");
        Track::new(
            TrackKind::Video,
            "",
            "",
            media_pieces(&list, &base()).unwrap(),
        )
    }

    #[test]
    fn plays_from_one_file() {
        let mut t = track(2);
        t.lens = vec![100, 60];
        let list = t.local_playlist(|o, n| format!("P/{o}-{n}"));
        assert!(list.contains("#EXTINF:4.00000,\nP/0-100\n#EXTINF:4.00000,\nP/100-60\n"));
        assert!(list.ends_with("#EXT-X-ENDLIST\n"));
        // What we write, we can read.
        let mut audio = track(1);
        audio.kind = TrackKind::Audio;
        audio.name = "a\"b".into();
        let master = local_master(&[t, audio], |i| format!("t{i}.m3u8"));
        let c = choose(&master, &base(), None).unwrap().unwrap();
        assert!(c.renditions[0].url.ends_with("/t0.m3u8"));
        assert_eq!(c.renditions[1].name, "ab");
    }

    #[test]
    fn continues_only_the_same_video() {
        let mut old = track(3);
        old.lens = vec![5, 6];
        let mut new = track(3);
        new.pieces[0].url += "?token=2";
        assert!(new.continue_from(&old));
        assert_eq!(new.bytes(), 11);
        assert!(!track(4).continue_from(&old));
    }

    #[test]
    fn splits_files() {
        let p = file_pieces(&base(), 25, 10);
        let ranges: Vec<_> = p.iter().map(|p| p.range.unwrap()).collect();
        assert_eq!(ranges, [(0, 9), (10, 19), (20, 24)]);
    }

    #[test]
    fn decrypts() {
        // openssl enc -aes-128-cbc -K 000102…0f -iv 0…01, "hello anymeplayr"
        let key: Vec<u8> = (0..16).collect();
        let iv = 1u128.to_be_bytes();
        let hex = include_str!("../testdata/aes128.hex").trim();
        let data: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(decrypt(data, &key, &iv).unwrap(), b"hello anymeplayr");
        assert!(decrypt(vec![0; 15], &key, &iv).is_err());
        assert!(decrypt(vec![0; 16], b"short", &iv).is_err());
    }

    #[test]
    fn same_episode_same_key() {
        let k = episode_key("ONE PIECE", Some(3), Some("Morgan vs. Luffy!"));
        assert_eq!(k, episode_key(" One-Piece ", Some(3), None));
        assert_ne!(k, episode_key("One Piece", Some(4), None));
        assert_ne!(
            episode_key("Film", None, Some("A")),
            episode_key("Film", None, Some("B"))
        );
    }

    #[test]
    fn names_are_safe() {
        assert_eq!(
            file_names("Fate/Zero", Some(3), Some("Who's \"there\"?")),
            ("Fate Zero".into(), "Episode 3 - Who's there".into())
        );
        assert_eq!(safe_name("../../etc"), "etc");
        assert_eq!(safe_name(" .. "), "Video");
        assert_eq!(safe_name("con"), "con_");
        assert!(safe_name(&"日本語 ".repeat(100)).len() <= 120);
        assert!(!safe_name(&"語".repeat(300)).is_empty());
    }
}
