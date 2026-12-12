//! Slot allocation for pooled GPU buffers (M22, section-level engine geometry): every
//! engine keeps each chunk column's geometry in one range of a buffer, so a live reload
//! rewrites only the chunks the game saved.
//!
//! [`RangeAlloc`] hands out ranges of `[0, capacity)` first fit by address and merges freed
//! neighbours. Units are whatever the caller counts (quads, `u32` words).

use std::collections::BTreeMap;

/// A first-fit allocator of ranges in `[0, capacity)` (see the module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RangeAlloc {
    capacity: u64,
    /// Free ranges: start → length, never touching each other.
    free: BTreeMap<u64, u64>,
    used: u64,
}

impl RangeAlloc {
    /// An allocator with all of `[0, capacity)` free.
    pub fn new(capacity: u64) -> Self {
        let mut free = BTreeMap::new();
        if capacity > 0 {
            free.insert(0, capacity);
        }
        Self {
            capacity,
            free,
            used: 0,
        }
    }

    /// The size of the managed space.
    pub fn capacity(&self) -> u64 {
        self.capacity
    }

    /// Units handed out and not freed.
    pub fn used(&self) -> u64 {
        self.used
    }

    /// The longest free range.
    pub fn largest_free(&self) -> u64 {
        self.free.values().copied().max().unwrap_or(0)
    }

    /// Takes `len` units at the lowest start where they fit; `None` if no free range is long
    /// enough. A zero length gets start 0 and takes nothing.
    pub fn alloc(&mut self, len: u64) -> Option<u64> {
        if len == 0 {
            return Some(0);
        }
        let (&start, &free) = self.free.iter().find(|&(_, &l)| l >= len)?;
        self.free.remove(&start);
        if free > len {
            self.free.insert(start + len, free - len);
        }
        self.used += len;
        Some(start)
    }

    /// Gives back `[start, start + len)`, which must have come from [`Self::alloc`].
    pub fn free(&mut self, start: u64, len: u64) {
        if len == 0 {
            return;
        }
        debug_assert!(start + len <= self.capacity);
        self.used -= len;
        self.insert_free(start, len);
    }

    /// Enlarges the space to `capacity` (no smaller than now); the new tail is free.
    pub fn grow(&mut self, capacity: u64) {
        if capacity <= self.capacity {
            return;
        }
        let old = self.capacity;
        self.capacity = capacity;
        self.insert_free(old, capacity - old);
    }

    fn insert_free(&mut self, mut start: u64, mut len: u64) {
        if let Some((&s, &l)) = self.free.range(..start).next_back()
            && s + l == start
        {
            self.free.remove(&s);
            start = s;
            len += l;
        }
        if let Some(l) = self.free.remove(&(start + len)) {
            len += l;
        }
        self.free.insert(start, len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_fit_reuses_freed_ranges_and_merges_them() {
        let mut a = RangeAlloc::new(10);
        assert_eq!(a.alloc(4), Some(0));
        assert_eq!(a.alloc(3), Some(4));
        assert_eq!(a.alloc(3), Some(7));
        assert_eq!(a.alloc(1), None);
        a.free(0, 4);
        assert_eq!(a.alloc(2), Some(0));
        assert_eq!(a.alloc(2), Some(2));
        a.free(4, 3);
        a.free(0, 2);
        a.free(2, 2);
        // 0..7 merged into one range.
        assert_eq!(a.largest_free(), 7);
        assert_eq!(a.used(), 3);
        assert_eq!(a.alloc(7), Some(0));
        assert_eq!(a.alloc(0), Some(0));
    }

    #[test]
    fn growing_frees_the_new_tail_next_to_a_free_end() {
        let mut a = RangeAlloc::new(4);
        assert_eq!(a.alloc(3), Some(0));
        assert_eq!(a.alloc(2), None);
        a.grow(8);
        assert_eq!(a.capacity(), 8);
        assert_eq!(a.largest_free(), 5);
        assert_eq!(a.alloc(5), Some(3));
        a.grow(2);
        assert_eq!(a.capacity(), 8);
    }
}
