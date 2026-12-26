//! Which pages of the shared heaps are free. It knows nothing of the GPU: a heap is whatever its
//! maker says, so that a million allocations can be tried without one.

use std::collections::BTreeMap;

/// The free pages of one heap.
struct Pages {
    /// Free ranges, start to length. No two touch.
    free: BTreeMap<u32, u32>,
    /// Pages below this have been handed out before, and may hold anything.
    used_to: u32,
    length: u32,
}

impl Pages {
    fn new(length: u32) -> Self {
        Self { free: BTreeMap::from([(0, length)]), used_to: 0, length }
    }

    /// The first range that is long enough: its start, and how many of its pages were used before.
    fn take(&mut self, count: u32) -> Option<(u32, u32)> {
        let (&start, &length) = self.free.iter().find(|&(_, &length)| length >= count)?;
        self.free.remove(&start);
        if length > count {
            self.free.insert(start + count, length - count);
        }
        let dirty = self.used_to.saturating_sub(start).min(count);
        self.used_to = self.used_to.max(start + count);
        Some((start, dirty))
    }

    /// Gives back what [`take`](Self::take) returned.
    fn give(&mut self, mut start: u32, mut count: u32) {
        if let Some((&before, &length)) = self.free.range(..start).next_back() {
            if before + length == start {
                self.free.remove(&before);
                start = before;
                count += length;
            }
        }
        if let Some(length) = self.free.remove(&(start + count)) {
            count += length;
        }
        self.free.insert(start, count);
    }

    fn is_empty(&self) -> bool {
        self.free.get(&0) == Some(&self.length)
    }
}

/// The shared heaps, all of one length.
pub(super) struct Arena<H> {
    /// A heap keeps its place until it is released.
    blocks: Vec<Option<(H, Pages)>>,
    length: u32,
}

pub(super) struct Taken<H> {
    pub heap: H,
    pub block: usize,
    pub page: u32,
    /// The pages from `page` that were used before.
    pub dirty: u32,
}

impl<H: Clone> Arena<H> {
    pub(super) fn new(length: u32) -> Self {
        Self { blocks: Vec::new(), length }
    }

    /// First fit, over the heaps in their order; a new heap comes from `make`. `count` is at most
    /// the length of a heap.
    pub(super) fn take<E>(&mut self, count: u32, make: impl FnOnce() -> Result<H, E>) -> Result<Taken<H>, E> {
        for (block, entry) in self.blocks.iter_mut().enumerate() {
            if let Some((heap, pages)) = entry {
                if let Some((page, dirty)) = pages.take(count) {
                    return Ok(Taken { heap: heap.clone(), block, page, dirty });
                }
            }
        }
        let heap = make()?;
        let mut pages = Pages::new(self.length);
        let block = self.blocks.iter().position(Option::is_none).unwrap_or(self.blocks.len());
        // An empty heap has room for anything no longer than it is.
        let (page, dirty) = pages.take(count).unwrap_or((0, 0));
        let entry = Some((heap.clone(), pages));
        match self.blocks.get_mut(block) {
            Some(place) => *place = entry,
            None => self.blocks.push(entry),
        }
        Ok(Taken { heap, block, page, dirty })
    }

    /// Gives pages back. A heap that is now empty is returned to be released, unless it is the
    /// only empty one: that one is kept as a spare.
    pub(super) fn give(&mut self, block: usize, page: u32, count: u32) -> Option<H> {
        let (_, pages) = self.blocks.get_mut(block)?.as_mut()?;
        pages.give(page, count);
        if !pages.is_empty() {
            return None;
        }
        let spare = self
            .blocks
            .iter()
            .enumerate()
            .any(|(i, entry)| i != block && entry.as_ref().is_some_and(|(_, pages)| pages.is_empty()));
        if spare {
            self.blocks[block].take().map(|(heap, _)| heap)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// xorshift64*, so that a failure can be had again.
    struct Random(u64);

    impl Random {
        fn below(&mut self, end: u64) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) % end
        }
    }

    #[test]
    fn a_million_random_allocations_and_frees_never_overlap() {
        const LENGTH: u32 = 4096;
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        let mut arena = Arena::new(LENGTH);
        let (mut made, mut released) = (0usize, 0usize);
        // Who holds each page of each heap, by the heap's number, and whether it was ever held.
        let mut pages: Vec<Vec<(bool, bool)>> = Vec::new();
        let mut held: Vec<(Taken<usize>, u32)> = Vec::new();
        for _ in 0..1_000_000 {
            if held.len() < 1500 && (held.is_empty() || random.below(2) == 0) {
                let count = match random.below(100) {
                    0 => 1 + random.below(u64::from(LENGTH)) as u32,
                    1..=9 => 1 + random.below(256) as u32,
                    _ => 1 + random.below(8) as u32,
                };
                let taken = arena
                    .take(count, || {
                        made += 1;
                        pages.push(vec![(false, false); LENGTH as usize]);
                        Ok::<_, ()>(pages.len() - 1)
                    })
                    .unwrap();
                let range = taken.page as usize..(taken.page + count) as usize;
                for (i, page) in pages[taken.heap][range].iter_mut().enumerate() {
                    assert!(!page.0, "overlap");
                    // What was held before is counted as dirty.
                    assert!(!page.1 || (i as u32) < taken.dirty, "a used page passed as new");
                    *page = (true, true);
                }
                held.push((taken, count));
            } else {
                let (taken, count) = held.swap_remove(random.below(held.len() as u64) as usize);
                let range = taken.page as usize..(taken.page + count) as usize;
                pages[taken.heap][range].iter_mut().for_each(|page| page.0 = false);
                if let Some(heap) = arena.give(taken.block, taken.page, count) {
                    assert!(pages[heap].iter().all(|page| !page.0), "a heap in use was released");
                    released += 1;
                }
            }
        }
        for (taken, count) in held {
            if arena.give(taken.block, taken.page, count).is_some() {
                released += 1;
            }
        }
        // Everything is back: one empty spare remains.
        assert_eq!(made - released, 1);
    }
}
