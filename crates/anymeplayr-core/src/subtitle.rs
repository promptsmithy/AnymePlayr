//! Subtitles: convert SRT and ASS/SSA to WebVTT (what `<video>` shows), and
//! a readable label from a subtitle file's address.
//!
//! Converting drops ASS styling (fonts, positions, karaoke). To keep it, the
//! player draws the original file, made harmless by `clean_ass`.

/// The subtitle file as WebVTT, or None if it isn't a format we know.
pub fn to_vtt(body: &str) -> Option<String> {
    let body = body
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let head = body.trim_start();
    if head.starts_with("WEBVTT") {
        // Pictures for a seek bar (`sprite.jpg#xywh=0,0,160,90`), not text.
        (!body.contains("#xywh=")).then_some(body)
    } else if looks_like_ass(&body) {
        Some(ass_to_vtt(&body))
    } else if body.contains("-->") {
        Some(srt_to_vtt(&body))
    } else {
        None
    }
}

fn looks_like_ass(body: &str) -> bool {
    body.trim_start().starts_with("[Script Info]") || body.contains("\n[Events]")
}

/// Largest ASS file the player draws; bigger ones are shown as plain text.
const MAX_ASS: usize = 8 * 1024 * 1024;

/// An ASS/SSA file that is safe to draw inside AnymePlayr's own UI, or None if this
/// isn't one. The renderer puts font names into CSS as they are, so whatever
/// could end the name and start another CSS rule is taken out. Attached fonts
/// and pictures are dropped.
pub fn clean_ass(body: &str) -> Option<String> {
    let body = body
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    if body.len() > MAX_ASS || !looks_like_ass(&body) {
        return None;
    }
    #[derive(PartialEq)]
    enum Part {
        Skip,
        Head,
        Events,
    }
    let mut part = Part::Skip;
    let mut out = String::with_capacity(body.len());
    for line in body.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            part = match line.to_ascii_lowercase().as_str() {
                "[script info]" | "[v4 styles]" | "[v4+ styles]" => Part::Head,
                "[events]" => Part::Events,
                _ => Part::Skip,
            };
            if part != Part::Skip {
                out.push_str(line);
                out.push('\n');
            }
            continue;
        }
        match part {
            Part::Skip => continue,
            // `;` starts a comment here.
            Part::Head if line.starts_with(';') => continue,
            Part::Head => out.extend(line.chars().filter(|c| !ends_css(*c))),
            Part::Events => clean_tags(line, &mut out),
        }
        out.push('\n');
    }
    Some(out)
}

fn ends_css(c: char) -> bool {
    matches!(c, '"' | '\'' | ';' | '\\' | '{' | '}' | '<' | '>') || c.is_control()
}

/// Dialogue as it is, except that its `{\tags}` are made proper.
fn clean_tags(line: &str, out: &mut String) {
    let mut rest = line;
    while let Some(at) = rest.find('{') {
        let (text, block) = rest.split_at(at);
        out.push_str(text);
        let end = block.find('}').unwrap_or(block.len());
        for (i, tag) in block[..end].split('\\').enumerate() {
            match (i, clean_tag(tag)) {
                (0, _) => out.push_str(tag),
                // All that's left of it is the end of the `\t(` around it.
                (_, tag) if tag.is_empty() || tag.starts_with(')') => out.push_str(&tag),
                (_, tag) => {
                    out.push('\\');
                    out.push_str(&tag);
                }
            }
        }
        rest = &block[end..];
    }
    out.push_str(rest);
}

/// One tag (without its `\`) as the renderer needs it: a font name that can't
/// end the CSS, numbers that are numbers. Fan-made files are full of typos
/// (`\fad(0,50)ord3`, `\t(fx.dur,…)`), which players shrug off, reading what
/// isn't a number as 0, but which stop the renderer. Empty drops the tag.
fn clean_tag(tag: &str) -> String {
    if tag.starts_with("fn") {
        return tag.chars().filter(|c| !ends_css(*c)).collect();
    }
    if let Some((name, args)) = tag.split_once('(') {
        let (args, tail) = args.find(')').map_or((args, ""), |i| args.split_at(i));
        let numbers: Vec<&str> = args.split(',').map(|a| number(a).unwrap_or("0")).collect();
        // Closes this tag, and maybe a `\t(` around it. Other text goes.
        let close: String = tail.chars().filter(|c| *c == ')').collect();
        return match (name.trim(), numbers.len()) {
            // `\t(from,to,speed,` with the tags it animates to come.
            ("t", n) if tail.is_empty() => {
                let given = if args.trim().ends_with(',') || args.trim().is_empty() {
                    n - 1
                } else {
                    n
                };
                let mut t = String::from("t(");
                for v in &numbers[..given.min(3)] {
                    t.push_str(v);
                    t.push(',');
                }
                t
            }
            ("t", _) => String::new(),
            ("fad" | "fade", 2 | 7) | ("move", 4 | 6) => {
                let close = if close.is_empty() { ")" } else { &close };
                format!("{name}({}{close}", numbers.join(","))
            }
            // Dropped, but not the end of a `\t(` around it.
            ("fad" | "fade" | "move", _) => close.get(1..).unwrap_or_default().to_string(),
            _ => format!("{name}({args}{close}"),
        };
    }
    // `fscx120`, `blur0.5`; but `\r` is followed by a style's name.
    let name = tag
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(tag.len());
    match number(&tag[name..]) {
        Some(n) if name > 0 && !tag.starts_with('r') => {
            let close: String = tag.chars().filter(|c| *c == ')').collect();
            format!("{}{n}{close}", &tag[..name])
        }
        _ => tag.to_string(),
    }
}

/// The number `s` starts with, if it does.
fn number(s: &str) -> Option<&str> {
    let s = s.trim_start();
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    let mut dot = false;
    let len = digits
        .find(|c: char| !(c.is_ascii_digit() || c == '.' && !std::mem::replace(&mut dot, true)))
        .unwrap_or(digits.len());
    let n = &s[..s.len() - digits.len() + len];
    n.parse::<f64>().is_ok().then_some(n)
}

/// Milliseconds of a WebVTT time, `[h:]mm:ss.mmm`.
fn vtt_ms(t: &str) -> Option<i64> {
    let (clock, ms) = t.trim().split_once('.')?;
    let seconds = clock.split(':').try_fold(0i64, |sum, part| {
        sum.checked_mul(60)?
            .checked_add(part.parse::<u32>().ok()?.into())
    })?;
    Some(seconds.checked_mul(1000)? + ms.parse::<u16>().ok().map(i64::from)?)
}

fn vtt_time(ms: i64) -> String {
    let (s, ms) = (ms / 1000, ms % 1000);
    format!("{:02}:{:02}:{:02}.{ms:03}", s / 3600, s / 60 % 60, s % 60)
}

/// One WebVTT file from the pieces of an HLS subtitle track, for a video whose
/// own clock (90 kHz) says `start` at its beginning.
pub fn join_vtt<'a>(pieces: impl IntoIterator<Item = &'a str>, start: i64) -> String {
    const WRAP: i64 = 1 << 33;
    let mut out = String::from("WEBVTT\n\n");
    let mut seen = std::collections::HashSet::new();
    for piece in pieces {
        let piece = piece.replace("\r\n", "\n");
        let mut blocks = piece.split("\n\n");
        // Which time of the video's clock this piece's times count from.
        let head = blocks.next().unwrap_or("");
        let map = head
            .lines()
            .find_map(|l| l.strip_prefix("X-TIMESTAMP-MAP="));
        let shift = map.map_or(0, |map| {
            let get = |name: &str| map.split(',').find_map(|p| p.trim().strip_prefix(name));
            let clock: i64 = get("MPEGTS:").and_then(|v| v.parse().ok()).unwrap_or(0);
            let local = get("LOCAL:").and_then(vtt_ms).unwrap_or(0);
            let ahead = (clock - start).rem_euclid(WRAP);
            let ahead = if ahead >= WRAP / 2 {
                ahead - WRAP
            } else {
                ahead
            };
            ahead / 90 - local
        });
        for block in blocks {
            let block = block.trim_matches('\n');
            if block.starts_with("STYLE") || block.starts_with("REGION") {
                if seen.insert(block.to_owned()) {
                    out.push_str(&format!("{block}\n\n"));
                }
                continue;
            }
            let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
            let Some((from, rest)) = lines.next().and_then(|l| l.split_once("-->")) else {
                continue;
            };
            let (to, settings) = rest.trim().split_once(' ').unwrap_or((rest.trim(), ""));
            let (Some(from), Some(to)) = (vtt_ms(from), vtt_ms(to)) else {
                continue;
            };
            if to + shift <= 0 {
                continue;
            }
            let text: Vec<&str> = lines.collect();
            let cue = format!(
                "{} --> {} {settings}",
                vtt_time((from + shift).max(0)),
                vtt_time(to + shift)
            );
            // A line that spans two pieces is in both.
            let cue = format!("{}\n{}\n\n", cue.trim_end(), text.join("\n"));
            if seen.insert(cue.clone()) {
                out.push_str(&cue);
            }
        }
    }
    out
}

/// SRT is WebVTT with commas in the timestamps and no header.
pub fn srt_to_vtt(body: &str) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for line in body.lines() {
        if line.contains("-->") {
            out.push_str(&line.replace(',', "."));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// ASS time "h:mm:ss.cc" → VTT "hh:mm:ss.mmm".
fn ass_time(t: &str) -> Option<String> {
    let mut parts = t.trim().split(':');
    let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
    let (sec, cs) = s.split_once('.').unwrap_or((s, "0"));
    let (h, m, sec): (u32, u32, u32) = (h.parse().ok()?, m.parse().ok()?, sec.parse().ok()?);
    let ms: u32 = format!("{cs:0<3}")[..3].parse().ok()?;
    Some(format!("{h:02}:{m:02}:{sec:02}.{ms:03}"))
}

/// `\p1` starts a drawing (signs, shapes), `\p0` goes back to text.
fn drawing(tags: &str) -> Option<bool> {
    tags.split('\\')
        .filter_map(|t| t.strip_prefix('p')?.trim().parse::<u32>().ok())
        .next_back()
        .map(|scale| scale > 0)
}

/// Dialogue text without override tags ({\b1}…) and drawings, with ASS line
/// breaks.
fn ass_text(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    let mut draws = false;
    while let Some((text, tail)) = rest.split_once('{') {
        if !draws {
            out.push_str(text);
        }
        let (tags, after) = tail.split_once('}').unwrap_or((tail, ""));
        draws = drawing(tags).unwrap_or(draws);
        rest = after;
    }
    if !draws {
        out.push_str(rest);
    }
    out.replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
        .replace("-->", "→")
        .trim()
        .to_string()
}

pub fn ass_to_vtt(body: &str) -> String {
    let mut fields: Vec<String> = Vec::new();
    let mut in_events = false;
    let mut cues: Vec<(String, String, String)> = Vec::new();
    for line in body.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_events = line.eq_ignore_ascii_case("[events]");
            continue;
        }
        if !in_events {
            continue;
        }
        if let Some(f) = line.strip_prefix("Format:") {
            fields = f
                .split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .collect();
        } else if let Some(d) = line.strip_prefix("Dialogue:") {
            if fields.is_empty() {
                continue;
            }
            // Text is last and may itself contain commas.
            let values: Vec<&str> = d.splitn(fields.len(), ',').collect();
            let get = |name: &str| {
                fields
                    .iter()
                    .position(|f| f == name)
                    .and_then(|i| values.get(i))
                    .copied()
            };
            let (Some(start), Some(end), Some(text)) = (get("start"), get("end"), get("text"))
            else {
                continue;
            };
            let (Some(start), Some(end)) = (ass_time(start), ass_time(end)) else {
                continue;
            };
            // Karaoke effects made by a script: a line for every letter.
            if get("effect").is_some_and(|e| e.trim() == "fx" || e.trim().ends_with("[fx]")) {
                continue;
            }
            let text = ass_text(text);
            if !text.is_empty() {
                cues.push((start, end, text));
            }
        }
    }
    cues.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::from("WEBVTT\n\n");
    for (start, end, text) in cues {
        // A blank line would end the cue early.
        let text = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        out.push_str(&format!("{start} --> {end}\n{text}\n\n"));
    }
    out
}

const LANGUAGES: &[(&[&str], &str)] = &[
    (&["en", "eng", "english"], "English"),
    (&["ja", "jp", "jpn", "japanese"], "Japanese"),
    (&["es", "spa", "spanish", "espanol"], "Spanish"),
    (&["pt", "por", "ptbr", "portuguese"], "Portuguese"),
    (&["fr", "fre", "fra", "french"], "French"),
    (&["de", "ger", "deu", "german"], "German"),
    (&["it", "ita", "italian"], "Italian"),
    (&["ar", "ara", "arabic"], "Arabic"),
    (&["ru", "rus", "russian"], "Russian"),
    (&["id", "ind", "indonesian"], "Indonesian"),
    (&["vi", "vie", "vietnamese"], "Vietnamese"),
    (&["th", "tha", "thai"], "Thai"),
    (&["zh", "chi", "zho", "chinese"], "Chinese"),
    (&["ko", "kor", "korean"], "Korean"),
    (&["hi", "hin", "hindi"], "Hindi"),
];

/// The name a site gives a subtitle ("en-US", "English (CC)"), made
/// presentable; the file's own name if that is empty.
pub fn label_from(given: &str, url: &str) -> String {
    let given: String = given.chars().filter(|c| !c.is_control()).take(40).collect();
    let given = given.trim();
    if given.is_empty() {
        return label_for(url);
    }
    // Only a code, maybe with a region: "en", "pt-BR".
    let code = given.split(['-', '_']).next().unwrap_or(given);
    let is_code = given.len() <= 7 && code.len() <= 3;
    LANGUAGES
        .iter()
        .find(|(codes, _)| is_code && codes.contains(&code.to_ascii_lowercase().as_str()))
        .map_or_else(|| given.to_string(), |(_, name)| name.to_string())
}

/// "English", "Spanish"… guessed from the file name; else the file name if it
/// reads like words, and plain "Subtitles" for "asset", "2qbdypv0"….
pub fn label_for(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file);
    let lower = path.to_ascii_lowercase();
    // The file name first, then the folders (".../eng/sub.vtt").
    let tokens: Vec<&str> = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .chain(lower.split(|c: char| !c.is_ascii_alphanumeric()))
        .collect();
    for token in tokens {
        let t = token.to_ascii_lowercase();
        if let Some((_, name)) = LANGUAGES
            .iter()
            .find(|(codes, _)| codes.contains(&t.as_str()))
        {
            return name.to_string();
        }
    }
    let words: Vec<&str> = stem.split(['-', '_', ' ', '.']).collect();
    let readable = words.len() > 1
        && words
            .iter()
            .all(|w| w.len() <= 12 && w.chars().all(|c| c.is_ascii_alphabetic()))
        && words.iter().any(|w| w.len() > 3);
    if readable {
        words.join(" ").chars().take(40).collect()
    } else {
        "Subtitles".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleaned_ass_keeps_its_look_but_no_css() {
        let file = concat!(
            "\u{feff}[Script Info]\r\n; PlayResX: 1\r\nPlayResY: 720\r\n",
            "[V4+ Styles]\r\nFormat: Name, Fontname, Fontsize\r\n",
            "Style: Main,Arial\";position:fixed;x:\",20\r\n",
            "[Fonts]\r\nfontname: evil.ttf\r\nABCD\r\n",
            "[Events]\r\nFormat: Start, End, Style, Text\r\n",
            "Dialogue: 0:00:01.00,0:00:02.00,Main,{\\an8\\fnTimes\";top:0;\\b1}Say \"hi\"; ok\\Nbye\r\n",
        );
        let clean = clean_ass(file).unwrap();
        assert!(clean.contains("PlayResY: 720"));
        assert!(!clean.contains("PlayResX"));
        assert!(clean.contains("Style: Main,Arialposition:fixedx:,20\n"));
        assert!(!clean.contains("evil") && !clean.contains("ABCD"));
        assert!(clean.contains(r#"{\an8\fnTimestop:0\b1}Say "hi"; ok\Nbye"#));
        assert!(to_vtt(&clean).unwrap().contains("Say \"hi\"; ok\nbye"));
        assert_eq!(clean_ass("WEBVTT\n\n"), None);
    }

    #[test]
    fn labels_from_the_site() {
        let url = "https://cdn.example/x/8f3a.vtt";
        assert_eq!(label_from("en-US", url), "English");
        assert_eq!(label_from("English (CC)", url), "English (CC)");
        assert_eq!(label_from("It's on", url), "It's on");
        assert_eq!(label_from(" \n", url), "Subtitles");
        assert_eq!(label_from(&"x".repeat(99), url).len(), 40);
    }

    #[test]
    fn typos_in_tags_are_mended() {
        for (tags, want) in [
            // Proper ones stay as they are.
            (
                r"\an8\pos(1,-2.5)\t(0,9,1.2,\clip(1,2,3,4)\fscx120)\1c&HFF&\r2nd\b1",
                r"\an8\pos(1,-2.5)\t(0,9,1.2,\clip(1,2,3,4)\fscx120)\1c&HFF&\r2nd\b1",
            ),
            (r"\t(\frz30)\t(2,\bord0)", r"\t(\frz30)\t(2,\bord0)"),
            (r"\clip(m 0 0 l 1 1)\p1", r"\clip(m 0 0 l 1 1)\p1"),
            (r"\fad(0,50)ord3\blur4", r"\fad(0,50)\blur4"),
            (r"\t(sy.dur,fx.dur,\fscx40)", r"\t(0,0,\fscx40)"),
            (r"\fad(5)\fade(1,x)\move(1,2,3)\b1", r"\fade(1,0)\b1"),
            (r"\fscy7{\blur0.5.1px", r"\fscy7\blur0.5"),
            (r"\fad(1,2", r"\fad(1,2)"),
            (r"\t(0,9,\bord1\fad(5))\b1", r"\t(0,9,\bord1)\b1"),
        ] {
            let mut out = String::new();
            clean_tags(&format!("{{{tags}}}(a) \\N"), &mut out);
            assert_eq!(out, format!("{{{want}}}(a) \\N"), "{tags}");
        }
        // Without a closing brace too, a font name can't get out.
        let mut out = String::new();
        clean_tags(r#"a{\fnX";top:0"#, &mut out);
        assert_eq!(out, r"a{\fnXtop:0");
    }

    #[test]
    fn karaoke_effects_are_not_text() {
        let vtt = ass_to_vtt(concat!(
            "[Events]\nFormat: Start, End, Effect, Text\n",
            "Dialogue: 0:00:01.00,0:00:02.00,fx,a\n",
            "Dialogue: 0:00:01.00,0:00:02.00,Effector [fx],b\n",
            "Dialogue: 0:00:01.00,0:00:02.00,,Hello\n",
        ));
        assert!(vtt.contains("Hello") && !vtt.contains("\na\n") && !vtt.contains("\nb\n"));
    }

    #[test]
    fn drawings_are_not_text() {
        assert_eq!(
            ass_text(r"{\an7\p1\pos(1,2)}m 0 0 l 10 10{\p0}Sign"),
            "Sign"
        );
        assert_eq!(ass_text(r"{\pos(4,5)\pbo3}Text"), "Text");
        assert_eq!(ass_text(r"{\p1}m 0 0 b 1 2 3"), "");
    }

    #[test]
    fn seek_bar_pictures_are_refused() {
        let vtt = "WEBVTT\n\n00:00.000 --> 00:05.000\ns.jpg#xywh=0,0,160,90\n";
        assert_eq!(to_vtt(vtt), None);
    }

    #[test]
    fn joins_hls_pieces() {
        let a = "WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000\n\n1\n00:01.000 --> 00:02.500 line:80%\nHello\nyou\n\n00:03.000 --> 00:05.000\nBoth\n";
        let b = "WEBVTT\r\nX-TIMESTAMP-MAP=LOCAL:00:00:04.000,MPEGTS:1260000\r\n\r\n00:00:03.000 --> 00:00:05.000\r\nBoth\r\n\r\n01:00:00.000 --> 01:00:01.000\r\nLate\r\n";
        // The video starts one second into its clock's 900000.
        assert_eq!(
            join_vtt([a, b], 810_000),
            "WEBVTT\n\n00:00:02.000 --> 00:00:03.500 line:80%\nHello\nyou\n\n\
             00:00:04.000 --> 00:00:06.000\nBoth\n\n\
             01:00:01.000 --> 01:00:02.000\nLate\n\n"
        );
        assert_eq!(
            join_vtt(["WEBVTT\n\n00:01.000 --> 00:02.000\nx"], 5),
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nx\n\n"
        );
    }

    #[test]
    fn srt() {
        let vtt = to_vtt("\u{feff}1\r\n00:00:01,000 --> 00:00:02,500\r\nHello, world\r\n").unwrap();
        assert_eq!(
            vtt,
            "WEBVTT\n\n1\n00:00:01.000 --> 00:00:02.500\nHello, world\n"
        );
    }

    #[test]
    fn vtt_unchanged() {
        assert_eq!(
            to_vtt("WEBVTT\n\n00:01.000 --> 00:02.000\nHi").unwrap(),
            "WEBVTT\n\n00:01.000 --> 00:02.000\nHi"
        );
    }

    #[test]
    fn ass() {
        let ass = "[Script Info]\nTitle: x\n\n[V4+ Styles]\nFormat: Name, Fontname\nStyle: Default,Arial\n\n[Events]\n\
            Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,0:00:05.20,0:00:07.00,Default,,0,0,0,,{\\i1}Second{\\i0}, line\\Nbreak\n\
            Dialogue: 0,0:00:01.00,0:00:02.5,Default,,0,0,0,,First\n\
            Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,not shown\n";
        assert_eq!(
            to_vtt(ass).unwrap(),
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.500\nFirst\n\n00:00:05.200 --> 00:00:07.000\nSecond, line\nbreak\n\n"
        );
    }

    #[test]
    fn unknown() {
        assert_eq!(to_vtt("<html>nope</html>"), None);
    }

    #[test]
    fn labels() {
        assert_eq!(label_for("https://cdn.ex/subs/ep1_eng.vtt?x=1"), "English");
        assert_eq!(label_for("https://cdn.ex/s/spa-4.srt"), "Spanish");
        assert_eq!(label_for("https://cdn.ex/en/track.vtt"), "English");
        assert_eq!(label_for("https://cdn.ex/s/abc123.vtt"), "Subtitles");
        assert_eq!(label_for("https://cdn.ex/s/asset.txt"), "Subtitles");
        assert_eq!(label_for("https://cdn.ex/s/signs-songs.vtt"), "signs songs");
    }
}
