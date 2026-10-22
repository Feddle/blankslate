//! Byte ranges: merged bad-range sets and the verify/quick region plans.

use super::{BadRange, MAX_BAD_RANGES, MAX_BAD_SECTORS};

/// A sorted, merged set of bad ranges with a hard cap (PRD §5.4: a dying device ends the job as failed with
/// the ranges so far instead of growing the list without bound).
pub struct RangeSet {
    ranges: Vec<BadRange>,
    sector: u64,
}

impl RangeSet {
    pub fn new(sector: u32) -> Self {
        Self {
            ranges: Vec::new(),
            sector: u64::from(sector),
        }
    }

    pub fn as_slice(&self) -> &[BadRange] {
        &self.ranges
    }

    pub fn into_vec(self) -> Vec<BadRange> {
        self.ranges
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// Adds `[off, off+len)`, merging overlapping and adjacent ranges. `Err(())` once the cap is exceeded
    /// (the range is still recorded).
    pub fn add(&mut self, off: u64, len: u64) -> Result<(), ()> {
        let mut start = off;
        let mut end = off + len;
        let first = self.ranges.partition_point(|r| r.off + r.len < start);
        let mut last = first;
        while last < self.ranges.len() && self.ranges[last].off <= end {
            start = start.min(self.ranges[last].off);
            end = end.max(self.ranges[last].off + self.ranges[last].len);
            last += 1;
        }
        self.ranges.splice(
            first..last,
            [BadRange {
                off: start,
                len: end - start,
            }],
        );
        let sectors: u64 = self.ranges.iter().map(|r| r.len / self.sector).sum();
        if self.ranges.len() > MAX_BAD_RANGES || sectors > MAX_BAD_SECTORS {
            Err(())
        } else {
            Ok(())
        }
    }

    /// True when any bad range intersects `[off, off+len)`.
    pub fn overlaps(&self, off: u64, len: u64) -> bool {
        let end = off + len;
        let i = self.ranges.partition_point(|r| r.off + r.len <= off);
        self.ranges.get(i).is_some_and(|r| r.off < end)
    }
}

/// `[off, off+len)` regions the first and last `edge` bytes cover; one region when they would touch.
pub fn edge_regions(size: u64, edge: u64) -> Vec<(u64, u64)> {
    if size <= edge.saturating_mul(2) {
        vec![(0, size)]
    } else {
        vec![(0, edge), (size - edge, edge)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_and_overlapping_ranges_merge() {
        let mut s = RangeSet::new(512);
        s.add(1024, 512).unwrap();
        s.add(0, 512).unwrap();
        s.add(512, 512).unwrap();
        assert_eq!(s.as_slice(), &[BadRange { off: 0, len: 1536 }]);
        s.add(4096, 512).unwrap();
        s.add(1024, 4096).unwrap();
        assert_eq!(s.as_slice(), &[BadRange { off: 0, len: 5120 }]);
        assert!(s.overlaps(5000, 512));
        assert!(!s.overlaps(5120, 512));
    }

    #[test]
    fn the_cap_is_enforced() {
        let mut s = RangeSet::new(512);
        let mut hit = false;
        for i in 0..=MAX_BAD_RANGES as u64 {
            hit |= s.add(i * 1024, 512).is_err();
        }
        assert!(hit);
    }

    #[test]
    fn edges() {
        assert_eq!(edge_regions(100, 64), vec![(0, 100)]);
        assert_eq!(edge_regions(128, 64), vec![(0, 128)]);
        assert_eq!(edge_regions(1024, 64), vec![(0, 64), (960, 64)]);
    }
}
