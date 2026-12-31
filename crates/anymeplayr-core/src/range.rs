//! HTTP byte ranges, and splitting files into chunks fetched in parallel.

/// Parse a `Range: bytes=START-[END]` header (single range only).
pub fn parse_range(header: &str) -> Option<(u64, Option<u64>)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start, end) = spec.split_once('-')?;
    let start: u64 = start.trim().parse().ok()?;
    let end = match end.trim() {
        "" => None,
        e => Some(e.parse::<u64>().ok().filter(|&e| e >= start)?),
    };
    Some((start, end))
}

/// The total size from a `Content-Range: bytes A-B/TOTAL` header.
pub fn total_from_content_range(header: &str) -> Option<u64> {
    header.rsplit_once('/')?.1.trim().parse().ok()
}

/// Fixed-size chunks of a file, so that pieces can be fetched in parallel
/// and cached independently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunks {
    pub size: u64,
}

impl Chunks {
    pub fn index_of(&self, byte: u64) -> u64 {
        byte / self.size
    }

    /// Inclusive byte range of chunk `index`, clipped to `total` if known.
    pub fn bounds(&self, index: u64, total: Option<u64>) -> (u64, u64) {
        let start = index * self.size;
        let mut end = start + self.size - 1;
        if let Some(t) = total {
            end = end.min(t.saturating_sub(1));
        }
        (start, end)
    }

    /// Number of chunks in a file of `total` bytes.
    pub fn count(&self, total: u64) -> u64 {
        total.div_ceil(self.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ranges() {
        assert_eq!(parse_range("bytes=0-"), Some((0, None)));
        assert_eq!(parse_range("bytes=0-1"), Some((0, Some(1))));
        assert_eq!(parse_range(" bytes=100-199 "), Some((100, Some(199))));
        assert_eq!(parse_range("bytes=5-4"), None);
        assert_eq!(parse_range("bytes=0-1,5-6"), None);
        assert_eq!(parse_range("items=0-1"), None);
    }

    #[test]
    fn reads_totals() {
        assert_eq!(
            total_from_content_range("bytes 0-1023/146515"),
            Some(146515)
        );
        assert_eq!(total_from_content_range("bytes 0-1023/*"), None);
    }

    #[test]
    fn chunk_math() {
        let c = Chunks { size: 100 };
        assert_eq!(c.index_of(0), 0);
        assert_eq!(c.index_of(250), 2);
        assert_eq!(c.bounds(2, None), (200, 299));
        assert_eq!(c.bounds(2, Some(250)), (200, 249));
        assert_eq!(c.count(250), 3);
        assert_eq!(c.count(300), 3);
    }
}
