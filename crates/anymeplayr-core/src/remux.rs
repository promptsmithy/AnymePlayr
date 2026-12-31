//! Repackage a downloaded MPEG-TS video as MP4, without re-encoding: the
//! picture and sound stay bit for bit the same. H.264 and AAC only (what HLS
//! almost always has). Anything unusual is an error, and the caller keeps the
//! original file.
//!
//! The media data is written while reading; only the index (a few bytes per
//! frame) is kept in memory and goes at the end of the file.

use std::io::{self, Read, Seek, SeekFrom, Write};

const PACKET: usize = 188;
const WRAP: i64 = 1 << 33;
/// Clock of MPEG-TS timestamps and of the MP4's video track.
const HZ: i64 = 90_000;
/// Junk skipped before giving up on finding the next packet.
const MAX_JUNK: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Info {
    /// Seconds.
    pub duration: f64,
    /// The stream's own time (90 kHz) at the start of the MP4.
    pub start: i64,
    pub bytes: u64,
}

type Res<T> = Result<T, String>;

fn io_err(e: io::Error) -> String {
    e.to_string()
}

/// Signed distance from `b` to `a` on the 33-bit clock.
fn clock_diff(a: i64, b: i64) -> i64 {
    let d = (a - b).rem_euclid(WRAP);
    if d >= WRAP / 2 { d - WRAP } else { d }
}

// ── Reading packets ────────────────────────────────────────────────────────

struct Packets<R> {
    input: R,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
}

impl<R: Read> Packets<R> {
    fn new(input: R) -> Self {
        Self {
            input,
            buf: Vec::new(),
            pos: 0,
            eof: false,
        }
    }

    /// Have at least `n` bytes ready, unless the file ends first.
    fn fill(&mut self, n: usize) -> Res<()> {
        while !self.eof && self.buf.len() - self.pos < n {
            self.buf.drain(..self.pos);
            self.pos = 0;
            let len = self.buf.len();
            self.buf.resize(len + 256 * PACKET, 0);
            let got = self.input.read(&mut self.buf[len..]).map_err(io_err)?;
            self.buf.truncate(len + got);
            self.eof = got == 0;
        }
        Ok(())
    }

    fn next(&mut self) -> Res<Option<[u8; PACKET]>> {
        let mut junk = 0;
        loop {
            self.fill(2 * PACKET)?;
            let rest = &self.buf[self.pos..];
            if rest.len() < PACKET {
                return Ok(None);
            }
            if rest[0] == 0x47 && rest.get(PACKET).is_none_or(|b| *b == 0x47 || junk == 0) {
                let packet = rest[..PACKET].try_into().unwrap();
                self.pos += PACKET;
                return Ok(Some(packet));
            }
            // Some servers put a fake image header before the video.
            self.pos += 1;
            junk += 1;
            if junk > MAX_JUNK {
                return Err("not an MPEG-TS video".into());
            }
        }
    }
}

// ── Demuxing ───────────────────────────────────────────────────────────────

#[derive(Default)]
struct Pes {
    pid: u16,
    data: Vec<u8>,
    last: Option<[u8; PACKET]>,
}

/// `(pts, dts, payload)` of a complete PES packet.
fn pes_payload(data: &[u8]) -> Res<(Option<i64>, Option<i64>, &[u8])> {
    let broken = || "a broken packet in the video".to_string();
    if data.len() < 9 || data[..3] != [0, 0, 1] {
        return Err(broken());
    }
    let time = |b: &[u8]| {
        (i64::from(b[0] >> 1 & 7) << 30)
            | (i64::from(b[1]) << 22)
            | (i64::from(b[2] >> 1) << 15)
            | (i64::from(b[3]) << 7)
            | i64::from(b[4] >> 1)
    };
    let start = 9 + data[8] as usize;
    let header = data.get(9..start).ok_or_else(broken)?;
    let flags = data[7] >> 6;
    let pts = (flags & 2 != 0 && header.len() >= 5).then(|| time(header));
    let dts = (flags == 3 && header.len() >= 10).then(|| time(&header[5..]));
    Ok((pts, dts.or(pts), &data[start..]))
}

/// The table section that starts in this packet's payload.
fn section(payload: &[u8]) -> Option<&[u8]> {
    let s = payload.get(1 + *payload.first()? as usize..)?;
    let len = 3 + (usize::from(s.get(1)? & 0x0f) << 8 | usize::from(*s.get(2)?));
    s.get(..len.checked_sub(4)?) // without the checksum
}

/// Keeps a track's time running evenly when the stream's clock jumps (an ad
/// break, or the clock starting over).
#[derive(Default)]
struct Clock {
    /// Added to the stream's times by the track that saw the last jump.
    shared: i64,
}

impl Clock {
    /// `raw` on the even timeline, given where this track expects to be.
    fn place(&mut self, own: &mut i64, raw: i64, expected: Option<i64>) -> i64 {
        const BACK: i64 = HZ / 2;
        const AHEAD: i64 = 3 * HZ;
        let Some(expected) = expected else {
            *own = self.shared;
            return raw + *own;
        };
        let fits = |offset: i64| (-BACK..=AHEAD).contains(&(raw + offset - expected));
        if !fits(*own) {
            if !fits(self.shared) {
                self.shared = expected - raw;
            }
            *own = self.shared;
        }
        raw + *own
    }
}

// ── The MP4's index ────────────────────────────────────────────────────────

#[derive(Default)]
struct Index {
    sizes: Vec<u32>,
    durations: Vec<u32>,
    /// Shown this much later than decoded.
    offsets: Vec<i32>,
    /// Numbers (from 1) of the frames that can be jumped to.
    sync: Vec<u32>,
    /// Position in the file, frames, and format (from 1).
    chunks: Vec<(u64, u32, u32)>,
}

struct Out<W> {
    file: W,
    pos: u64,
    /// Which track wrote last: its chunk can grow.
    last: Option<Kind>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Video,
    Audio,
}

impl<W: Write> Out<W> {
    fn sample(&mut self, kind: Kind, index: &mut Index, format: u32, data: &[u8]) -> Res<()> {
        match index.chunks.last_mut() {
            Some((_, n, f)) if self.last == Some(kind) && *f == format => *n += 1,
            _ => index.chunks.push((self.pos, 1, format)),
        }
        self.last = Some(kind);
        self.file.write_all(data).map_err(io_err)?;
        self.pos += data.len() as u64;
        index.sizes.push(data.len() as u32);
        Ok(())
    }
}

// ── Video ──────────────────────────────────────────────────────────────────

/// The parts between Annex B start codes.
fn nal_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i + 2] > 1 {
            i += 3;
        } else if data[i..i + 3] == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let ends = starts.iter().skip(1).map(|s| s - 3).chain([data.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(&s, e)| {
            let nal = &data[s..e];
            let len = nal.iter().rposition(|b| *b != 0).map_or(0, |n| n + 1);
            &nal[..len]
        })
        .filter(|n| !n.is_empty())
        .collect()
}

struct Bits {
    data: Vec<u8>,
    pos: usize,
}

impl Bits {
    /// Without the bytes that keep start codes out of the data.
    fn new(nal: &[u8]) -> Self {
        let mut data = Vec::with_capacity(nal.len());
        for &b in nal {
            if !(b == 3 && data.ends_with(&[0, 0])) {
                data.push(b);
            }
        }
        Self { data, pos: 0 }
    }
    fn bit(&mut self) -> Option<u32> {
        let b = self.data.get(self.pos / 8)? >> (7 - self.pos % 8) & 1;
        self.pos += 1;
        Some(b.into())
    }
    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0u32, |v, _| Some(v << 1 | self.bit()?))
    }
    /// Unsigned and signed Exp-Golomb codes.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }
    fn se(&mut self) -> Option<i32> {
        let v = self.ue()? as i32;
        Some(if v % 2 == 0 { -(v / 2) } else { v / 2 + 1 })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Picture {
    width: u16,
    height: u16,
    /// Shape of a pixel.
    aspect: (u32, u32),
    high: bool,
    chroma: u8,
    luma_depth: u8,
    chroma_depth: u8,
}

fn parse_sps(sps: &[u8]) -> Option<Picture> {
    let mut b = Bits::new(sps.get(1..)?);
    let profile = b.bits(8)?;
    b.bits(16)?;
    b.ue()?;
    let high = [100, 110, 122, 244, 44, 83, 86, 118, 128].contains(&profile);
    let (mut chroma, mut luma_depth, mut chroma_depth, mut separate) = (1, 0, 0, false);
    if high {
        chroma = b.ue()?;
        separate = chroma == 3 && b.bit()? == 1;
        luma_depth = b.ue()?;
        chroma_depth = b.ue()?;
        b.bit()?;
        if b.bit()? == 1 {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if b.bit()? == 0 {
                    continue;
                }
                let (mut last, mut next) = (8i32, 8i32);
                for _ in 0..if i < 6 { 16 } else { 64 } {
                    if next != 0 {
                        next = (last + b.se()?).rem_euclid(256);
                    }
                    if next != 0 {
                        last = next;
                    }
                }
            }
        }
    }
    b.ue()?;
    match b.ue()? {
        0 => {
            b.ue()?;
        }
        1 => {
            b.bit()?;
            b.se()?;
            b.se()?;
            for _ in 0..b.ue()?.min(255) {
                b.se()?;
            }
        }
        _ => {}
    }
    b.ue()?;
    b.bit()?;
    let width = b.ue()?.checked_add(1)?.checked_mul(16)?;
    let rows = b.ue()?.checked_add(1)?.checked_mul(16)?;
    let frames_only = b.bit()?;
    if frames_only == 0 {
        b.bit()?;
    }
    b.bit()?;
    let mut height = rows.checked_mul(2 - frames_only)?;
    let mut width = width;
    if b.bit()? == 1 {
        let (x, y) = match chroma {
            _ if separate => (1, 1),
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        };
        let y = y * (2 - frames_only);
        let (l, r, t, bottom) = (b.ue()?, b.ue()?, b.ue()?, b.ue()?);
        width = width.checked_sub(l.checked_add(r)?.checked_mul(x)?)?;
        height = height.checked_sub(t.checked_add(bottom)?.checked_mul(y)?)?;
    }
    let mut aspect = (1, 1);
    if b.bit()? == 1 && b.bit()? == 1 {
        const SHAPES: [(u32, u32); 17] = [
            (1, 1),
            (1, 1),
            (12, 11),
            (10, 11),
            (16, 11),
            (40, 33),
            (24, 11),
            (20, 11),
            (32, 11),
            (80, 33),
            (18, 11),
            (15, 11),
            (64, 33),
            (160, 99),
            (4, 3),
            (3, 2),
            (2, 1),
        ];
        aspect = match b.bits(8)? {
            255 => (b.bits(16)?, b.bits(16)?),
            n => *SHAPES.get(n as usize).unwrap_or(&(1, 1)),
        };
        if aspect.0 == 0 || aspect.1 == 0 {
            aspect = (1, 1);
        }
    }
    Some(Picture {
        width: width.try_into().ok().filter(|w| *w > 0)?,
        height: height.try_into().ok().filter(|h| *h > 0)?,
        aspect,
        high,
        chroma: chroma as u8,
        luma_depth: luma_depth as u8,
        chroma_depth: chroma_depth as u8,
    })
}

/// Decoder setup: the stream's SPS and PPS.
#[derive(PartialEq)]
struct Format {
    sps: Vec<Vec<u8>>,
    pps: Vec<Vec<u8>>,
    picture: Picture,
}

#[derive(Default)]
struct Video {
    index: Index,
    formats: Vec<Format>,
    /// Format of the frames now (from 1).
    format: u32,
    offset: i64,
    /// Decode time of the last frame.
    last: Option<i64>,
    /// Decode time and show time of the first frame, and its raw show time.
    first: Option<(i64, i64, i64)>,
}

impl Video {
    fn frame<W: Write>(&mut self, pes: &[u8], clock: &mut Clock, out: &mut Out<W>) -> Res<()> {
        let (pts, dts, data) = pes_payload(pes)?;
        let (Some(pts), Some(dts)) = (pts, dts) else {
            return Err("a frame without a time".into());
        };
        let (mut sps, mut pps) = (Vec::new(), Vec::new());
        let (mut sample, mut sync, mut frames, mut picture) = (Vec::new(), false, 0, false);
        for nal in nal_units(data) {
            match nal[0] & 0x1f {
                7 => sps.push(nal.to_vec()),
                8 => pps.push(nal.to_vec()),
                9 => frames += 1,
                10..=12 => {}
                kind => {
                    picture |= (1..=5).contains(&kind);
                    // A full picture, or a "recovery point" to start from.
                    sync |= kind == 5 || (kind == 6 && nal.get(1) == Some(&6));
                    sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                    sample.extend_from_slice(nal);
                }
            }
        }
        if frames > 1 {
            return Err("several frames in one packet".into());
        }
        if !sps.is_empty() {
            let picture = parse_sps(&sps[0]).ok_or("an unknown picture format")?;
            let new = Format { sps, pps, picture };
            let at = self.formats.iter().position(|f| *f == new);
            self.format = match at {
                Some(i) => i as u32 + 1,
                None if new.pps.is_empty() => return Err("an incomplete picture format".into()),
                None => {
                    self.formats.push(new);
                    self.formats.len() as u32
                }
            };
        } else if let Some(p) = pps.first() {
            let known = |f: &Format| f.pps.contains(p);
            if self.format == 0 || !known(&self.formats[self.format as usize - 1]) {
                return Err("the picture format changes".into());
            }
        }
        if !picture || self.format == 0 {
            return Ok(()); // nothing to show, or nothing to decode it with yet
        }

        let step = i64::from(self.index.durations.last().copied().unwrap_or(3600));
        let expected = self.last.map(|l| l + step);
        let mut time = clock.place(&mut self.offset, dts, expected);
        let shown = time + clock_diff(pts, dts);
        if let Some(last) = self.last {
            time = time.max(last + 1);
            self.index.durations.push((time - last) as u32);
        } else {
            self.first = Some((time, shown, pts));
        }
        self.last = Some(time);
        self.index.offsets.push((shown - time) as i32);
        out.sample(Kind::Video, &mut self.index, self.format, &sample)?;
        if sync || self.index.sizes.len() == 1 {
            self.index.sync.push(self.index.sizes.len() as u32);
        }
        Ok(())
    }

    fn finish(&mut self) {
        // The last frame stays as long as the one before it.
        while self.index.durations.len() < self.index.sizes.len() {
            let last = self.index.durations.last().copied().unwrap_or(3600);
            self.index.durations.push(last);
        }
    }
}

// ── Audio ──────────────────────────────────────────────────────────────────

const RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];
const FRAME: i64 = 1024;

#[derive(Default)]
struct Audio {
    index: Index,
    /// Profile, sample rate index, channels.
    config: Option<(u8, u8, u8)>,
    rest: Vec<u8>,
    offset: i64,
    /// Time of the first frame, and its raw time.
    first: Option<(i64, i64)>,
    /// Length so far, in samples.
    length: i64,
}

impl Audio {
    fn rate(&self) -> i64 {
        self.config
            .map_or(48000, |c| i64::from(RATES[c.1 as usize]))
    }

    fn end(&self) -> Option<i64> {
        self.first.map(|(t, _)| t + self.length * HZ / self.rate())
    }

    fn packet<W: Write>(&mut self, pes: &[u8], clock: &mut Clock, out: &mut Out<W>) -> Res<()> {
        let (pts, _, data) = pes_payload(pes)?;
        // Bytes of a frame that began in the packet before.
        let carried = self.rest.len();
        self.rest.extend_from_slice(data);
        let data = std::mem::take(&mut self.rest);
        let mut at = 0;
        let mut pts = pts;
        while data.len() - at >= 7 {
            let h = &data[at..];
            if h[0] != 0xff || h[1] & 0xf6 != 0xf0 {
                at += 1;
                continue;
            }
            let config = (h[2] >> 6, h[2] >> 2 & 15, (h[2] & 1) << 2 | h[3] >> 6);
            let len = usize::from(h[3] & 3) << 11 | usize::from(h[4]) << 3 | usize::from(h[5] >> 5);
            let head = if h[1] & 1 == 0 { 9 } else { 7 };
            if len <= head || config.1 as usize >= RATES.len() {
                at += 1;
                continue;
            }
            if h.len() < len {
                break;
            }
            if config.2 == 0 || h[6] & 3 != 0 {
                return Err("an unusual audio format".into());
            }
            if *self.config.get_or_insert(config) != config {
                return Err("the audio format changes".into());
            }
            // The packet's time belongs to the first frame that starts in it.
            let time = if at >= carried { pts.take() } else { None };
            if self.place(time, clock) {
                out.sample(Kind::Audio, &mut self.index, 1, &h[head..len])?;
                self.index.durations.push(FRAME as u32);
                self.length += FRAME;
            }
            at += len;
        }
        self.rest = data[at..].to_vec();
        Ok(())
    }

    /// Line up with the packet's time. False: this frame is a repeat.
    fn place(&mut self, raw: Option<i64>, clock: &mut Clock) -> bool {
        let Some(raw) = raw else {
            return self.first.is_some();
        };
        let expected = self.end();
        let time = clock.place(&mut self.offset, raw, expected);
        let Some(expected) = expected else {
            self.first = Some((time, raw));
            return true;
        };
        let off = (time - expected) * self.rate() / HZ;
        if off.abs() <= 2 * FRAME {
            return true; // rounding
        }
        if off < 0 {
            return false;
        }
        // Silence: the frame before it lasts longer.
        if let Some(d) = self.index.durations.last_mut() {
            *d += off as u32;
            self.length += off;
        }
        true
    }
}

// ── Writing boxes ──────────────────────────────────────────────────────────

fn boxed(out: &mut Vec<u8>, name: &[u8; 4], body: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(name);
    body(out);
    let len = (out.len() - start) as u32;
    out[start..start + 4].copy_from_slice(&len.to_be_bytes());
}

fn put(out: &mut Vec<u8>, values: &[u32]) {
    for v in values {
        out.extend_from_slice(&v.to_be_bytes());
    }
}

const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];
/// Clock of the whole movie.
const MOVIE_HZ: i64 = 1000;

/// Runs of equal values: `(count, value)`.
fn runs<T: Copy + PartialEq>(values: &[T]) -> Vec<(u32, T)> {
    let mut out: Vec<(u32, T)> = Vec::new();
    for &v in values {
        match out.last_mut() {
            Some((n, last)) if *last == v => *n += 1,
            _ => out.push((1, v)),
        }
    }
    out
}

struct TrackBox<'a> {
    id: u32,
    kind: Kind,
    index: &'a Index,
    hz: i64,
    /// Movie time before it begins (90 kHz).
    delay: i64,
    /// Skipped at the start, in the track's own clock.
    skip: i64,
    /// In 1/65536 pixels.
    size: (u32, u32),
    entries: Vec<u8>,
    entry_count: u32,
}

impl TrackBox<'_> {
    fn media_length(&self) -> i64 {
        self.index.durations.iter().map(|d| i64::from(*d)).sum()
    }
    /// How long it's shown, in the movie's clock.
    fn shown(&self) -> i64 {
        self.media_length() * MOVIE_HZ / self.hz
    }
    fn delay_ms(&self) -> i64 {
        self.delay * MOVIE_HZ / HZ
    }

    fn write(&self, out: &mut Vec<u8>) {
        let video = self.kind == Kind::Video;
        boxed(out, b"trak", |o| {
            boxed(o, b"tkhd", |o| {
                let length = (self.delay_ms() + self.shown()) as u32;
                put(o, &[3, 0, 0, self.id, 0, length, 0, 0, 0]);
                put(o, &[if video { 0 } else { 0x0100_0000 }]);
                put(o, &MATRIX);
                put(o, &[self.size.0, self.size.1]);
            });
            boxed(o, b"edts", |o| {
                boxed(o, b"elst", |o| {
                    let delay = self.delay_ms();
                    put(o, &[0, 1 + u32::from(delay > 0)]);
                    if delay > 0 {
                        put(o, &[delay as u32, u32::MAX, 0x10000]);
                    }
                    put(o, &[self.shown() as u32, self.skip as u32, 0x10000]);
                });
            });
            boxed(o, b"mdia", |o| {
                boxed(o, b"mdhd", |o| {
                    let length = self.media_length() as u64;
                    put(o, &[0x0100_0000, 0, 0, 0, 0, self.hz as u32]);
                    o.extend_from_slice(&length.to_be_bytes());
                    put(o, &[0x55c4_0000]); // language: unknown
                });
                boxed(o, b"hdlr", |o| {
                    let (kind, name) = match self.kind {
                        Kind::Video => (b"vide", "Video\0"),
                        Kind::Audio => (b"soun", "Sound\0"),
                    };
                    put(o, &[0, 0]);
                    o.extend_from_slice(kind);
                    put(o, &[0, 0, 0]);
                    o.extend_from_slice(name.as_bytes());
                });
                boxed(o, b"minf", |o| {
                    match self.kind {
                        Kind::Video => boxed(o, b"vmhd", |o| put(o, &[1, 0, 0])),
                        Kind::Audio => boxed(o, b"smhd", |o| put(o, &[0, 0])),
                    }
                    boxed(o, b"dinf", |o| {
                        boxed(o, b"dref", |o| {
                            put(o, &[0, 1]);
                            boxed(o, b"url ", |o| put(o, &[1]));
                        });
                    });
                    boxed(o, b"stbl", |o| self.tables(o));
                });
            });
        });
    }

    fn tables(&self, o: &mut Vec<u8>) {
        let index = self.index;
        boxed(o, b"stsd", |o| {
            put(o, &[0, self.entry_count]);
            o.extend_from_slice(&self.entries);
        });
        boxed(o, b"stts", |o| {
            let runs = runs(&index.durations);
            put(o, &[0, runs.len() as u32]);
            runs.iter().for_each(|(n, d)| put(o, &[*n, *d]));
        });
        if index.offsets.iter().any(|c| *c != 0) {
            boxed(o, b"ctts", |o| {
                let runs = runs(&index.offsets);
                put(o, &[0x0100_0000, runs.len() as u32]);
                runs.iter().for_each(|(n, c)| put(o, &[*n, *c as u32]));
            });
        }
        if self.kind == Kind::Video {
            boxed(o, b"stss", |o| {
                put(o, &[0, index.sync.len() as u32]);
                put(o, &index.sync);
            });
        }
        boxed(o, b"stsc", |o| {
            let mut rows: Vec<[u32; 3]> = Vec::new();
            for (i, (_, n, format)) in index.chunks.iter().enumerate() {
                if rows.last().is_none_or(|r| r[1..] != [*n, *format]) {
                    rows.push([i as u32 + 1, *n, *format]);
                }
            }
            put(o, &[0, rows.len() as u32]);
            rows.iter().for_each(|r| put(o, r));
        });
        boxed(o, b"stsz", |o| {
            put(o, &[0, 0, index.sizes.len() as u32]);
            put(o, &index.sizes);
        });
        boxed(o, b"co64", |o| {
            put(o, &[0, index.chunks.len() as u32]);
            for (pos, ..) in &index.chunks {
                o.extend_from_slice(&pos.to_be_bytes());
            }
        });
    }
}

fn video_entry(o: &mut Vec<u8>, f: &Format) {
    boxed(o, b"avc1", |o| {
        put(o, &[0, 1, 0, 0, 0, 0]);
        o.extend_from_slice(&f.picture.width.to_be_bytes());
        o.extend_from_slice(&f.picture.height.to_be_bytes());
        put(o, &[0x0048_0000, 0x0048_0000, 0]);
        o.extend_from_slice(&[0, 1]);
        o.extend_from_slice(&[0; 32]);
        o.extend_from_slice(&[0, 0x18, 0xff, 0xff]);
        boxed(o, b"avcC", |o| {
            o.push(1);
            o.extend_from_slice(&f.sps[0][1..4]);
            o.push(0xff); // frame parts have 4-byte lengths
            let mut list = |mark: u8, all: &[Vec<u8>]| {
                o.push(mark | all.len() as u8);
                for p in all {
                    o.extend_from_slice(&(p.len() as u16).to_be_bytes());
                    o.extend_from_slice(p);
                }
            };
            list(0xe0, &f.sps);
            list(0, &f.pps);
            if f.picture.high {
                let p = &f.picture;
                o.extend_from_slice(&[
                    0xfc | p.chroma,
                    0xf8 | p.luma_depth,
                    0xf8 | p.chroma_depth,
                    0,
                ]);
            }
        });
        let (h, v) = f.picture.aspect;
        if h != v {
            boxed(o, b"pasp", |o| put(o, &[h, v]));
        }
    });
}

/// Decoder setup for AAC. Low sample rates are HE-AAC, which plays at twice
/// the rate: ADTS can't say so, and streams often have the wrong profile. The
/// same rule as hls.js, so a download sounds like the stream did.
fn audio_setup((_, rate, channels): (u8, u8, u8)) -> Vec<u8> {
    const LOW_COMPLEXITY: u8 = 2;
    const HIGH_EFFICIENCY: u8 = 5;
    let start = |kind: u8| u16::from(kind) << 11 | u16::from(rate) << 7 | u16::from(channels) << 3;
    if rate < 6 {
        return start(LOW_COMPLEXITY).to_be_bytes().to_vec();
    }
    let doubled = rate - 3;
    let [a, b] = (start(HIGH_EFFICIENCY) | u16::from(doubled >> 1)).to_be_bytes();
    vec![a, b, (doubled & 1) << 7 | LOW_COMPLEXITY << 2, 0]
}

fn audio_entry(o: &mut Vec<u8>, config: (u8, u8, u8)) {
    let setup = audio_setup(config);
    let (_, rate, channels) = config;
    let extra = setup.len() as u8;
    // Channel setup 7 means 8 channels.
    let count = if channels == 7 {
        8
    } else {
        u32::from(channels)
    };
    boxed(o, b"mp4a", |o| {
        put(o, &[0, 1, 0, 0, count << 16 | 16, 0]);
        // Rates over 65535 don't fit here; the setup below has the real one.
        let hz = RATES[rate as usize];
        put(o, &[if hz < 65536 { hz << 16 } else { 0 }]);
        boxed(o, b"esds", |o| {
            put(o, &[0]);
            o.extend_from_slice(&[3, 23 + extra, 0, 0, 0]);
            o.extend_from_slice(&[4, 15 + extra, 0x40, 0x15, 0, 0, 0]);
            put(o, &[0, 0]);
            o.extend_from_slice(&[5, extra]);
            o.extend_from_slice(&setup);
            o.extend_from_slice(&[6, 1, 2]);
        });
    });
}

// ── The whole job ──────────────────────────────────────────────────────────

/// Write the MPEG-TS video `input` as an MP4 to `output`.
pub fn ts_to_mp4(input: impl Read, mut output: impl Write + Seek) -> Res<Info> {
    let mut head = Vec::new();
    boxed(&mut head, b"ftyp", |o| {
        o.extend_from_slice(b"isom\0\0\x02\0isomiso2avc1mp41")
    });
    let media = head.len() as u64;
    // Its size is filled in at the end.
    head.extend_from_slice(b"\0\0\0\x01mdat\0\0\0\0\0\0\0\0");
    output.write_all(&head).map_err(io_err)?;
    let mut out = Out {
        file: io::BufWriter::with_capacity(1 << 20, &mut output),
        pos: head.len() as u64,
        last: None,
    };

    let (mut video, mut audio) = (Video::default(), Audio::default());
    let mut clock = Clock::default();
    let mut tables = None;
    let (mut v, mut a) = (Pes::default(), Pes::default());
    let mut packets = Packets::new(input);
    while let Some(p) = packets.next()? {
        let pid = u16::from(p[1] & 0x1f) << 8 | u16::from(p[2]);
        let start = p[1] & 0x40 != 0;
        let skip = match p[3] >> 4 & 3 {
            1 => 4,
            3 => 5 + p[4] as usize,
            _ => continue, // no data
        };
        let Some(payload) = p.get(skip..).filter(|d| !d.is_empty()) else {
            continue;
        };
        if pid == 0 && start {
            // Which packet number has the list of streams.
            tables = section(payload).and_then(|s| {
                let entry = s
                    .get(8..)?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .find(|e| e[..2] != [0, 0])?;
                Some(u16::from(entry[2] & 0x1f) << 8 | u16::from(entry[3]))
            });
            continue;
        }
        if Some(pid) == tables && start {
            let s = section(payload).ok_or("an unusual stream list")?;
            let (new_v, new_a) = streams(s)?;
            // Finish what's there before its number changes.
            if v.pid != new_v {
                flush(&mut v, |d| video.frame(d, &mut clock, &mut out))?;
                v.pid = new_v;
            }
            if a.pid != new_a {
                flush(&mut a, |d| audio.packet(d, &mut clock, &mut out))?;
                a.pid = new_a;
            }
            continue;
        }
        let is_video = pid == v.pid;
        if pid == 0 || !(is_video || pid == a.pid) {
            continue;
        }
        if p[3] & 0xc0 != 0 {
            return Err("this video is scrambled".into());
        }
        let pes = if is_video { &mut v } else { &mut a };
        if pes.last == Some(p) {
            continue; // sent twice
        }
        pes.last = Some(p);
        if start {
            if is_video {
                flush(pes, |d| video.frame(d, &mut clock, &mut out))?;
            } else {
                flush(pes, |d| audio.packet(d, &mut clock, &mut out))?;
            }
        } else if pes.data.is_empty() {
            continue; // the middle of something whose start is missing
        }
        pes.data.extend_from_slice(payload);
    }
    flush(&mut v, |d| video.frame(d, &mut clock, &mut out))?;
    flush(&mut a, |d| audio.packet(d, &mut clock, &mut out))?;
    video.finish();

    let Some((decoded, shown, raw)) = video.first else {
        return Err("no picture".into());
    };
    let begin = audio.first.map_or(shown, |(t, _)| t.min(shown));
    let mut entries = Vec::new();
    video
        .formats
        .iter()
        .for_each(|f| video_entry(&mut entries, f));
    let picture = &video.formats[0].picture;
    let wide = u64::from(picture.width) * u64::from(picture.aspect.0) * 65536;
    let mut tracks = vec![TrackBox {
        id: 1,
        kind: Kind::Video,
        index: &video.index,
        hz: HZ,
        delay: shown - begin,
        skip: (shown - decoded).max(0),
        size: (
            (wide / u64::from(picture.aspect.1)) as u32,
            u32::from(picture.height) << 16,
        ),
        entries,
        entry_count: video.formats.len() as u32,
    }];
    if let (Some(config), Some((t, _))) = (audio.config, audio.first) {
        let mut entries = Vec::new();
        audio_entry(&mut entries, config);
        tracks.push(TrackBox {
            id: 2,
            kind: Kind::Audio,
            index: &audio.index,
            hz: audio.rate(),
            delay: t - begin,
            skip: 0,
            size: (0, 0),
            entries,
            entry_count: 1,
        });
    }
    let length = tracks.iter().map(|t| t.delay_ms() + t.shown()).max();
    let length = length.unwrap_or(0);

    let mut moov = Vec::new();
    boxed(&mut moov, b"moov", |o| {
        boxed(o, b"mvhd", |o| {
            put(o, &[0, 0, 0, MOVIE_HZ as u32, length as u32]);
            put(o, &[0x10000, 0x0100_0000, 0, 0]);
            put(o, &MATRIX);
            put(o, &[0, 0, 0, 0, 0, 0, tracks.len() as u32 + 1]);
        });
        tracks.iter().for_each(|t| t.write(o));
    });
    let end = out.pos;
    out.file.write_all(&moov).map_err(io_err)?;
    out.file.flush().map_err(io_err)?;
    drop(out);
    output.seek(SeekFrom::Start(media + 8)).map_err(io_err)?;
    output
        .write_all(&(end - media).to_be_bytes())
        .and_then(|()| output.flush())
        .map_err(io_err)?;
    Ok(Info {
        duration: length as f64 / MOVIE_HZ as f64,
        start: (raw - (shown - begin)).rem_euclid(WRAP),
        bytes: end + moov.len() as u64,
    })
}

fn flush(pes: &mut Pes, f: impl FnOnce(&[u8]) -> Res<()>) -> Res<()> {
    let data = std::mem::take(&mut pes.data);
    if data.is_empty() { Ok(()) } else { f(&data) }
}

/// Packet numbers of the video and audio (0: none) in a program's stream list.
fn streams(section: &[u8]) -> Res<(u16, u16)> {
    let odd = || "an unusual stream list".to_string();
    let info = section.get(10..12).ok_or_else(odd)?;
    let mut rest = section
        .get(12 + (usize::from(info[0] & 0x0f) << 8 | usize::from(info[1]))..)
        .ok_or_else(odd)?;
    let (mut video, mut audio) = (0, 0);
    while let [kind, p1, p2, l1, l2, after @ ..] = rest {
        let pid = u16::from(p1 & 0x1f) << 8 | u16::from(*p2);
        let slot = match kind {
            0x1b => &mut video,
            0x0f => &mut audio,
            0x05 | 0x15 | 0x86 => &mut 0, // data, not picture or sound
            k => return Err(format!("a format MP4 conversion doesn't know ({k:#x})")),
        };
        if *slot != 0 {
            return Err("several pictures or sounds in one video".into());
        }
        *slot = pid;
        rest = after
            .get(usize::from(l1 & 0x0f) << 8 | usize::from(*l2)..)
            .ok_or_else(odd)?;
    }
    if video == 0 {
        return Err("no picture".into());
    }
    Ok((video, audio))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// 1280×720, High profile (from x264).
    const SPS: [u8; 25] = [
        0x67, 0x64, 0x00, 0x1f, 0xac, 0xd9, 0x40, 0x50, 0x05, 0xbb, 0x01, 0x10, 0x00, 0x00, 0x03,
        0x00, 0x10, 0x00, 0x00, 0x03, 0x03, 0xc0, 0xf1, 0x83, 0x19,
    ];
    const PPS: [u8; 6] = [0x68, 0xeb, 0xe3, 0xcb, 0x22, 0xc0];

    fn packets(pid: u16, data: &[u8], out: &mut Vec<u8>) {
        let mut first = true;
        for part in data.chunks(180) {
            let count = (out.len() / PACKET % 16) as u8;
            let gap = 184 - part.len(); // always filled up
            out.extend_from_slice(&[
                0x47,
                (first as u8) << 6 | (pid >> 8) as u8,
                pid as u8,
                0x30 | count,
            ]);
            out.push(gap as u8 - 1);
            if gap > 1 {
                out.push(0);
                out.extend(std::iter::repeat_n(0xff, gap - 2));
            }
            out.extend_from_slice(part);
            first = false;
        }
    }

    fn table(pid: u16, body: &[u8], out: &mut Vec<u8>) {
        let len = body.len() + 4;
        let mut s = vec![0, if pid == 0 { 0 } else { 2 }, 0xb0, len as u8];
        s.extend_from_slice(body);
        s.extend_from_slice(&[0; 4]);
        packets(pid, &s, out);
    }

    fn pes(pid: u16, pts: i64, dts: i64, data: &[u8], out: &mut Vec<u8>) {
        let time = |mark: u8, t: i64| {
            let t = t.rem_euclid(WRAP);
            [
                mark << 4 | ((t >> 30) as u8 & 7) << 1 | 1,
                (t >> 22) as u8,
                ((t >> 15) as u8) << 1 | 1,
                (t >> 7) as u8,
                (t as u8) << 1 | 1,
            ]
        };
        let mut p = vec![0, 0, 1, 0xe0, 0, 0, 0x80, 0xc0, 10];
        p.extend_from_slice(&time(3, pts));
        p.extend_from_slice(&time(1, dts));
        p.extend_from_slice(data);
        packets(pid, &p, out);
    }

    fn aac(n: usize) -> Vec<u8> {
        // LC, 48 kHz, stereo, 20 bytes a frame.
        let len = 27u8;
        let mut f = vec![0xff, 0xf1, 0x4c, 0x80, len >> 3, len << 5 | 0x1f, 0xfc];
        f.extend_from_slice(&[7; 20]);
        f.repeat(n)
    }

    /// `n` frames at 25 fps and their sound, from time `t`.
    fn segment(t: i64, n: i64, out: &mut Vec<u8>) {
        table(0, &[0, 1, 0xc1, 0, 0, 0, 1, 0xf0, 0], out);
        let streams = [
            0, 1, 0xc1, 0, 0, 0xe1, 0, 0xf0, 0, 0x1b, 0xe1, 0, 0xf0, 0, 0x0f, 0xe1, 1, 0xf0, 0,
        ];
        table(0x1000, &streams, out);
        for i in 0..n {
            let dts = t + i * 3600;
            let mut frame = vec![0, 0, 0, 1, 9, 0xf0];
            if i == 0 {
                for p in [&SPS[..], &PPS] {
                    frame.extend_from_slice(&[0, 0, 0, 1]);
                    frame.extend_from_slice(p);
                }
            }
            frame.extend_from_slice(&[0, 0, 1, if i == 0 { 0x65 } else { 0x41 }]);
            frame.extend_from_slice(&[0x9a; 500]);
            pes(0x100, dts + 7200, dts, &frame, out);
            if i % 8 == 0 {
                pes(0x101, dts + 7200, dts + 7200, &aac(15), out); // 15 × 1024 = 320 ms
            }
        }
    }

    /// The first box called `name`, wherever it is.
    fn find<'a>(data: &'a [u8], name: &[u8; 4]) -> &'a [u8] {
        let at = data.windows(4).position(|w| w == name).expect("box");
        let len = u32::from_be_bytes(data[at - 4..at].try_into().unwrap()) as usize;
        &data[at + 4..at - 4 + len]
    }
    fn number(b: &[u8], at: usize) -> u32 {
        u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
    }

    fn convert(ts: &[u8]) -> (Info, Vec<u8>) {
        let mut out = Cursor::new(Vec::new());
        let info = ts_to_mp4(ts, &mut out).unwrap();
        (info, out.into_inner())
    }

    #[test]
    fn reads_the_picture_size() {
        let p = parse_sps(&SPS).unwrap();
        assert_eq!((p.width, p.height, p.aspect), (1280, 720, (1, 1)));
    }

    #[test]
    fn sound_setup() {
        assert_eq!(audio_setup((1, 3, 2)), [0x11, 0x90]); // LC, 48 kHz
        // Labelled "Main" at 22 kHz: HE-AAC, 44.1 kHz.
        assert_eq!(audio_setup((0, 7, 2)), [0x2b, 0x92, 0x08, 0x00]);
    }

    #[test]
    fn converts() {
        let mut ts = Vec::new();
        segment(900_000, 48, &mut ts);
        let (info, mp4) = convert(&ts);
        assert_eq!(info.bytes, mp4.len() as u64);
        assert!((info.duration - 1.92).abs() < 0.01, "{}", info.duration);
        assert_eq!(info.start, 907_200);
        let sizes = find(&mp4, b"stsz");
        assert_eq!(number(sizes, 8), 48);
        assert_eq!(number(sizes, 12), 4 + 501);
        // The first frame is where the index says.
        let at = number(find(&mp4, b"co64"), 12) as usize;
        assert_eq!(mp4[at..at + 6], [0, 0, 1, 0xf5, 0x65, 0x9a]);
        assert_eq!(number(find(&mp4, b"stss"), 4), 1);
    }

    #[test]
    fn clock_jumps_leave_no_gap() {
        let mut ts = Vec::new();
        segment(WRAP - 60_000, 48, &mut ts); // starts over in the middle
        segment(50_000_000, 48, &mut ts); // an ad
        segment(1000, 48, &mut ts);
        let (info, mp4) = convert(&ts);
        assert!((info.duration - 5.76).abs() < 0.05, "{}", info.duration);
        assert_eq!(number(find(&mp4, b"stsz"), 8), 144);
        // Every frame the same length.
        assert_eq!(
            find(&mp4, b"stts")[4..],
            [0, 0, 0, 1, 0, 0, 0, 144, 0, 0, 14, 16]
        );
    }

    #[test]
    fn skips_a_fake_header() {
        let mut ts = b"\x89PNG and more".to_vec();
        segment(0, 8, &mut ts);
        assert!(convert(&ts).0.duration > 0.3);
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        let run = |ts: &[u8]| ts_to_mp4(ts, Cursor::new(Vec::new()));
        assert!(run(b"").is_err());
        assert!(run(&[7; 4000]).is_err());
        let mut hevc = Vec::new();
        table(0, &[0, 1, 0xc1, 0, 0, 0, 1, 0xf0, 0], &mut hevc);
        table(
            0x1000,
            &[0, 1, 0xc1, 0, 0, 0xe1, 0, 0xf0, 0, 0x24, 0xe1, 0, 0xf0, 0],
            &mut hevc,
        );
        assert!(run(&hevc).unwrap_err().contains("0x24"));
    }
}
