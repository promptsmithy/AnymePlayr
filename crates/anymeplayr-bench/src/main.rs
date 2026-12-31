//! anymeplayr-bench: does downloading in parallel make buffering faster?
//!
//! Downloads the same pieces of a stream with different numbers of parallel
//! requests, over HTTP/2 (all requests share one connection, as AnymePlayr does by
//! default) and over HTTP/1.1 (one connection per request, like a download
//! manager), and prints the throughput of each.
//!
//! ```text
//! cargo run -p anymeplayr-bench --release -- [--hls URL] [--mp4 URL]
//!     [--referer URL] [--segments 12] [--chunks 16] [--reps 2] [--conns 1,4,8,12]
//! ```
//!
//! Point `--hls` at a media or master playlist and `--mp4` at a file that
//! supports range requests (`none` skips one). Many video servers need the
//! page the player was on as `--referer`. Use your own site's stream URLs to see what
//! helps there; the defaults are public test streams.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anymeplayr_core::playlist::media_segments;
use anymeplayr_core::range::{Chunks, total_from_content_range};
use tokio::sync::Semaphore;
use url::Url;

static REFERER: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Proto {
    Http2,
    Http1,
}

impl Proto {
    fn label(self) -> &'static str {
        match self {
            Proto::Http2 => "HTTP/2 (1 shared connection)",
            Proto::Http1 => "HTTP/1.1 (separate connections)",
        }
    }
    fn client(self) -> reqwest::Client {
        let b = reqwest::Client::builder()
            .user_agent(UA)
            .timeout(Duration::from_secs(60));
        match self {
            Proto::Http2 => b.build(),
            Proto::Http1 => b.http1_only().build(),
        }
        .unwrap()
    }
}

/// One piece to download: URL and optional inclusive byte range.
type Piece = (Url, Option<(u64, u64)>);

/// Results collected for one setting across repetitions.
struct Row {
    proto: Proto,
    conns: usize,
    mbps: Vec<f64>,
    secs: Vec<f64>,
    first: Vec<f64>,
    errors: usize,
}

struct RunResult {
    bytes: u64,
    secs: f64,
    errors: usize,
    first_piece_secs: f64,
}

async fn run(client: &reqwest::Client, pieces: &[Piece], conns: usize) -> RunResult {
    let sem = Arc::new(Semaphore::new(conns));
    let start = Instant::now();
    let mut handles = Vec::new();
    for (i, (url, range)) in pieces.iter().cloned().enumerate() {
        let (client, sem) = (client.clone(), sem.clone());
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await.unwrap();
            let mut req = client.get(url);
            if let Some((a, b)) = range {
                req = req.header("Range", format!("bytes={a}-{b}"));
            }
            let res = async {
                let resp = req.send().await.ok()?;
                if !resp.status().is_success() {
                    return None;
                }
                resp.bytes().await.ok().map(|b| b.len() as u64)
            }
            .await;
            (i, res, start.elapsed().as_secs_f64())
        }));
    }
    let (mut bytes, mut errors, mut first) = (0, 0, 0.0);
    for h in handles {
        let (i, res, at) = h.await.unwrap();
        match res {
            Some(n) => bytes += n,
            None => errors += 1,
        }
        if i == 0 {
            first = at;
        }
    }
    RunResult {
        bytes,
        secs: start.elapsed().as_secs_f64(),
        errors,
        first_piece_secs: first,
    }
}

async fn hls_pieces(client: &reqwest::Client, url: &Url, n: usize) -> Vec<Piece> {
    let text = client
        .get(url.clone())
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    if text.contains("#EXT-X-STREAM-INF") {
        // Master playlist: use its first variant.
        let variant = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .and_then(|l| url.join(l).ok())
            .expect("master playlist without variants");
        return Box::pin(hls_pieces(client, &variant, n)).await;
    }
    let segs =
        media_segments(&text, url).expect("no segments (byte-range playlists aren't supported)");
    segs.into_iter().take(n).map(|u| (u, None)).collect()
}

async fn mp4_pieces(client: &reqwest::Client, url: &Url, n: u64) -> Vec<Piece> {
    let resp = client
        .get(url.clone())
        .header("Range", "bytes=0-0")
        .send()
        .await
        .unwrap();
    let total = resp
        .headers()
        .get("content-range")
        .and_then(|v| v.to_str().ok())
        .and_then(total_from_content_range)
        .expect("server doesn't support range requests");
    let chunks = Chunks { size: 1024 * 1024 };
    (0..n.min(chunks.count(total)))
        .map(|i| (url.clone(), Some(chunks.bounds(i, Some(total)))))
        .collect()
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

async fn bench(name: &str, pieces: &[Piece], conns: &[usize], reps: usize) {
    println!("\n== {name}: {} pieces ==", pieces.len());
    println!(
        "{:<34} {:>6} {:>10} {:>9} {:>11} {:>7}",
        "protocol", "conns", "MB/s", "total s", "1st piece s", "errors"
    );
    let mut rows: Vec<Row> = Vec::new();
    for proto in [Proto::Http2, Proto::Http1] {
        for &c in conns {
            rows.push(Row {
                proto,
                conns: c,
                mbps: vec![],
                secs: vec![],
                first: vec![],
                errors: 0,
            });
        }
    }
    // Interleave repetitions so network changes over time hit every setting equally.
    for _ in 0..reps {
        for row in rows.iter_mut() {
            let client = row.proto.client(); // fresh client: no warm connections between settings
            let r = run(&client, pieces, row.conns).await;
            row.mbps.push(r.bytes as f64 / 1e6 / r.secs);
            row.secs.push(r.secs);
            row.first.push(r.first_piece_secs);
            row.errors += r.errors;
        }
    }
    for row in rows {
        println!(
            "{:<34} {:>6} {:>10.1} {:>9.2} {:>11.2} {:>7}",
            row.proto.label(),
            row.conns,
            median(row.mbps),
            median(row.secs),
            median(row.first),
            row.errors
        );
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let hls = arg(&args, "--hls").unwrap_or(
        "https://test-streams.mux.dev/x36xhzz/url_0/193039199_mp4_h264_aac_hd_7.m3u8".into(),
    );
    let mp4 = arg(&args, "--mp4")
        .unwrap_or("https://test-videos.co.uk/vids/bigbuckbunny/mp4/h264/1080/Big_Buck_Bunny_1080_10s_30MB.mp4".into());
    let segments: usize = arg(&args, "--segments")
        .and_then(|s| s.parse().ok())
        .unwrap_or(12);
    let chunks: u64 = arg(&args, "--chunks")
        .and_then(|s| s.parse().ok())
        .unwrap_or(16);
    let reps: usize = arg(&args, "--reps")
        .and_then(|s| s.parse().ok())
        .unwrap_or(2);
    let conns: Vec<usize> = arg(&args, "--conns")
        .unwrap_or("1,4,8,12".into())
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();

    REFERER.set(arg(&args, "--referer")).unwrap();
    let setup = Proto::Http2.client();
    println!("reps per setting: {reps} (median shown); parallel downloads: {conns:?}");
    if hls != "none" {
        let pieces = hls_pieces(&setup, &Url::parse(&hls).unwrap(), segments).await;
        bench(&format!("HLS segments ({hls})"), &pieces, &conns, reps).await;
    }
    if mp4 != "none" {
        let pieces = mp4_pieces(&setup, &Url::parse(&mp4).unwrap(), chunks).await;
        bench(&format!("MP4 1 MB chunks ({mp4})"), &pieces, &conns, reps).await;
    }
}
