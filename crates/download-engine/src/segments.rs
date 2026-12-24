//! Segment table with dynamic allocation: an idle connection takes an unclaimed segment,
//! or splits the one with the most data left.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Segment {
    pub start: u64,
    /// Exclusive.
    pub end: u64,
    /// Bytes written from `start`.
    pub done: u64,
    #[serde(skip)]
    pub claimed: bool,
}

impl Segment {
    pub fn pos(&self) -> u64 {
        self.start + self.done
    }
    pub fn remaining(&self) -> u64 {
        self.end - self.pos()
    }
}

pub fn initial(total: u64, parts: u64, min_size: u64) -> Vec<Segment> {
    let n = (total / min_size.max(1)).clamp(1, parts.max(1));
    (0..n)
        .map(|i| {
            let at = |k: u64| (total as u128 * k as u128 / n as u128) as u64;
            Segment {
                start: at(i),
                end: at(i + 1),
                done: 0,
                claimed: false,
            }
        })
        .filter(|s| s.end > s.start)
        .collect()
}

/// Returns the index of a segment for an idle worker, splitting if needed.
pub fn claim(segs: &mut Vec<Segment>, min_size: u64) -> Option<usize> {
    if let Some(i) = segs.iter().position(|s| !s.claimed && s.remaining() > 0) {
        segs[i].claimed = true;
        return Some(i);
    }
    let (i, left) = segs
        .iter()
        .enumerate()
        .map(|(i, s)| (i, s.remaining()))
        .max_by_key(|&(_, r)| r)?;
    if left < min_size.saturating_mul(2) {
        return None;
    }
    let mid = segs[i].pos() + left / 2;
    let end = segs[i].end;
    segs[i].end = mid;
    segs.push(Segment {
        start: mid,
        end,
        done: 0,
        claimed: true,
    });
    Some(segs.len() - 1)
}

/// True if the segments cover `0..total` exactly once. Guards against a damaged state file.
pub fn valid(segs: &[Segment], total: u64) -> bool {
    let mut sorted: Vec<_> = segs.iter().collect();
    sorted.sort_by_key(|s| s.start);
    let mut at = 0;
    for s in sorted {
        if s.start != at || s.end < s.start || s.done > s.end - s.start {
            return false;
        }
        at = s.end;
    }
    at == total
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn covers_file_after_splits() {
        let total = 150 * 1024 * 1024 * 1024u64; // larger than 100 GB
        let mut s = initial(total, 4, 1 << 20);
        for _ in 0..20 {
            claim(&mut s, 1 << 20).unwrap();
        }
        assert!(valid(&s, total));
    }
    #[test]
    fn small_files_are_not_split() {
        let mut s = initial(1000, 8, 1 << 20);
        assert_eq!(s.len(), 1);
        assert!(claim(&mut s, 1 << 20).is_some());
        assert!(claim(&mut s, 1 << 20).is_none());
    }
    #[test]
    fn rejects_gaps() {
        let s = vec![Segment {
            start: 1,
            end: 10,
            done: 0,
            claimed: false,
        }];
        assert!(!valid(&s, 10));
    }
}
