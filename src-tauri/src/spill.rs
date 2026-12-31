//! Watched video in temporary files, so that going back is quick without
//! keeping it all in memory. Only for the video that's open: the files go when
//! the player closes, and whatever a crash left goes at the next start.
//!
//! Everything here is optional: if a file can't be written or read, the piece
//! is simply downloaded again.

use crate::fetcher::Fetched;
use bytes::Bytes;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Index {
    /// File number, and the answer without its body.
    pieces: HashMap<String, (u64, Fetched, usize)>,
    /// Oldest first.
    order: VecDeque<String>,
    bytes: usize,
    next: u64,
    /// Counts `clear`, so a file finished after it isn't kept.
    round: u64,
}

pub struct Spill {
    dir: PathBuf,
    /// The oldest pieces go beyond this many bytes. 0: keep nothing.
    max: AtomicUsize,
    index: Mutex<Index>,
}

fn head(f: &Fetched) -> Fetched {
    Fetched {
        status: f.status,
        final_url: f.final_url.clone(),
        content_type: f.content_type.clone(),
        content_range: f.content_range.clone(),
        accept_ranges: f.accept_ranges.clone(),
        body: Bytes::new(),
    }
}

impl Spill {
    /// `root` is AnymePlayr's own folder for this, and is emptied.
    pub fn new(root: &Path, max: usize) -> std::io::Result<Self> {
        // Another AnymePlayr that is still running then downloads again; it must not
        // find this one's files under its own names.
        let _ = fs::remove_dir_all(root);
        let dir = root.join(std::process::id().to_string());
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            max: AtomicUsize::new(max),
            index: Mutex::default(),
        })
    }

    fn file(&self, n: u64) -> PathBuf {
        self.dir.join(n.to_string())
    }

    /// Files over a smaller limit go with the next piece.
    pub fn set_max(&self, max: usize) {
        self.max.store(max, Ordering::Relaxed);
    }

    /// Keep a piece. Blocks on the disk.
    pub fn put(&self, key: String, piece: &Arc<Fetched>) {
        let max = self.max.load(Ordering::Relaxed);
        if max == 0 {
            return self.clear();
        }
        let (n, round) = {
            let mut index = self.index.lock().unwrap();
            if index.pieces.contains_key(&key) {
                return;
            }
            index.next += 1;
            (index.next, index.round)
        };
        let file = self.file(n);
        if let Err(e) = fs::write(&file, &piece.body) {
            log::debug!("video file: {e}");
            let _ = fs::remove_file(&file);
            return;
        }
        let mut gone = Vec::new();
        {
            let mut index = self.index.lock().unwrap();
            if index.round != round || index.pieces.contains_key(&key) {
                gone.push(n);
            } else {
                let len = piece.body.len();
                index.pieces.insert(key.clone(), (n, head(piece), len));
                index.order.push_back(key);
                index.bytes += len;
                while index.bytes > max {
                    let Some(old) = index.order.pop_front() else {
                        break;
                    };
                    if let Some((n, _, len)) = index.pieces.remove(&old) {
                        index.bytes -= len;
                        gone.push(n);
                    }
                }
            }
        }
        for n in gone {
            let _ = fs::remove_file(self.file(n));
        }
    }

    /// A piece kept earlier. Blocks on the disk.
    pub fn get(&self, key: &str) -> Option<Fetched> {
        let (n, mut piece, len) = {
            let index = self.index.lock().unwrap();
            let (n, piece, len) = index.pieces.get(key)?;
            (*n, head(piece), *len)
        };
        let body = fs::read(self.file(n)).ok().filter(|b| b.len() == len)?;
        piece.body = body.into();
        Some(piece)
    }

    /// Delete everything.
    pub fn clear(&self) {
        let pieces = {
            let mut index = self.index.lock().unwrap();
            index.round += 1;
            index.order.clear();
            index.bytes = 0;
            std::mem::take(&mut index.pieces)
        };
        for (n, _, _) in pieces.into_values() {
            let _ = fs::remove_file(self.file(n));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(text: &str) -> Arc<Fetched> {
        Arc::new(Fetched {
            status: 206,
            final_url: url::Url::parse("https://cdn.example/a.ts").unwrap(),
            content_type: Some("video/mp2t".into()),
            content_range: Some("bytes 0-3/9".into()),
            accept_ranges: None,
            body: Bytes::copy_from_slice(text.as_bytes()),
        })
    }

    #[test]
    fn keeps_the_newest_until_closed() {
        let root = std::env::temp_dir().join(format!("anymeplayr-spill-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("left by a crash"), "x").unwrap();
        let s = Spill::new(&root, 8).unwrap();
        assert!(!root.join("left by a crash").exists());
        let files = || fs::read_dir(&s.dir).unwrap().count();

        s.put("a".into(), &piece("aaaa"));
        s.put("a".into(), &piece("again"));
        s.put("b".into(), &piece("bbbb"));
        let a = s.get("a").unwrap();
        assert_eq!((a.status, &a.body[..]), (206, &b"aaaa"[..]));
        assert_eq!(a.content_range.as_deref(), Some("bytes 0-3/9"));
        // Full: the oldest goes.
        s.put("c".into(), &piece("cccc"));
        assert!(s.get("a").is_none() && s.get("b").is_some() && s.get("c").is_some());
        assert_eq!(files(), 2);
        // A file that isn't what was written is no answer.
        let n = s.index.lock().unwrap().pieces["c"].0;
        fs::write(s.file(n), "c").unwrap();
        assert!(s.get("c").is_none());

        s.clear();
        assert!(s.get("b").is_none());
        assert_eq!(files(), 0);
        // Turned off: what's there goes too.
        s.put("d".into(), &piece("dddd"));
        s.set_max(0);
        s.put("e".into(), &piece("eeee"));
        assert_eq!(files(), 0);
        fs::remove_dir_all(&root).unwrap();
    }
}
