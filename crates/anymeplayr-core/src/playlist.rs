//! Rewriting HLS playlists so every URI goes back through AnymePlayr's proxy.

use url::Url;

/// True if `body` looks like an HLS playlist.
pub fn is_hls(body: &[u8]) -> bool {
    let start = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
    start.trim_ascii_start().starts_with(b"#EXTM3U")
}

/// Rewrite every URI in an HLS playlist. Relative URIs are resolved against
/// `base` first, then passed to `map`, which returns the replacement.
///
/// Covers plain URI lines (variants, segments) and `URI="…"` attributes in
/// tags such as `EXT-X-KEY`, `EXT-X-MEDIA`, `EXT-X-MAP` and
/// `EXT-X-I-FRAME-STREAM-INF`. URIs that cannot be resolved are left as is.
pub fn rewrite_hls(body: &str, base: &Url, mut map: impl FnMut(&Url) -> String) -> String {
    let mut out = String::with_capacity(body.len() * 2);
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push_str(line);
        } else if trimmed.starts_with('#') {
            out.push_str(&rewrite_uri_attr(line, base, &mut map));
        } else {
            match base.join(trimmed) {
                Ok(abs) => out.push_str(&map(&abs)),
                Err(_) => out.push_str(line),
            }
        }
        out.push('\n');
    }
    out
}

fn rewrite_uri_attr(line: &str, base: &Url, map: &mut impl FnMut(&Url) -> String) -> String {
    const KEY: &str = "URI=\"";
    let Some(start) = line.find(KEY).map(|i| i + KEY.len()) else {
        return line.to_string();
    };
    let Some(len) = line[start..].find('"') else {
        return line.to_string();
    };
    let uri = &line[start..start + len];
    match base.join(uri) {
        Ok(abs) if !uri.starts_with("data:") => {
            format!("{}{}{}", &line[..start], map(&abs), &line[start + len..])
        }
        _ => line.to_string(),
    }
}

/// The segment URLs of an HLS *media* playlist, in order, resolved against
/// `base`. `None` for master playlists and for playlists using
/// `EXT-X-BYTERANGE` (segments share one file; not worth prefetching).
pub fn media_segments(body: &str, base: &Url) -> Option<Vec<Url>> {
    if body.contains("#EXT-X-STREAM-INF") || body.contains("#EXT-X-BYTERANGE") {
        return None;
    }
    let segments: Vec<Url> = body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| base.join(l).ok())
        .collect();
    (!segments.is_empty()).then_some(segments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_playlists() {
        assert!(is_hls(b"#EXTM3U\n#EXT-X-VERSION:3"));
        assert!(is_hls(b"\xEF\xBB\xBF  \n#EXTM3U"));
        assert!(!is_hls(b"<html>"));
    }

    #[test]
    fn rewrites_variants_segments_and_attributes() {
        let base = Url::parse("https://cdn.example/show/ep1/master.m3u8?tok=1").unwrap();
        let body = "#EXTM3U\n\
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"s\",NAME=\"en\",URI=\"subs/en.m3u8\"\n\
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=1280x720\n\
720p/index.m3u8\n\
#EXT-X-KEY:METHOD=AES-128,URI=\"https://keys.example/k1\"\n\
#EXTINF:4.0,\n\
/abs/seg1.ts\n\
#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"data:text/plain;base64,AAAA\"\n";
        let out = rewrite_hls(body, &base, |u| format!("P[{u}]"));
        assert!(out.contains("URI=\"P[https://cdn.example/show/ep1/subs/en.m3u8]\""));
        assert!(out.contains("\nP[https://cdn.example/show/ep1/720p/index.m3u8]\n"));
        assert!(out.contains("URI=\"P[https://keys.example/k1]\""));
        assert!(out.contains("\nP[https://cdn.example/abs/seg1.ts]\n"));
        assert!(out.contains("URI=\"data:text/plain;base64,AAAA\""));
        assert!(out.contains("RESOLUTION=1280x720"));
    }

    #[test]
    fn lists_media_segments_only() {
        let base = Url::parse("https://cdn.example/v/720p/index.m3u8").unwrap();
        let media = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:4,\nseg0.ts\n#EXTINF:4,\n/x/seg1.ts\n#EXT-X-ENDLIST\n";
        let segs = media_segments(media, &base).unwrap();
        assert_eq!(
            segs.iter().map(Url::as_str).collect::<Vec<_>>(),
            [
                "https://cdn.example/v/720p/seg0.ts",
                "https://cdn.example/x/seg1.ts"
            ]
        );
        assert!(
            media_segments("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\na.m3u8\n", &base).is_none()
        );
        assert!(media_segments("#EXTM3U\n#EXT-X-BYTERANGE:100@0\nall.ts\n", &base).is_none());
    }
}
