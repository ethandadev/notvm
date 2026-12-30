//! What the devices wrote to RAM by themselves: code kept from those pages is no longer theirs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Pages of 4 KiB that a device wrote to, until the memory asks. Written and read while the processor stands
/// still, but from any thread.
#[derive(Debug, Default)]
pub struct Dma {
    any: AtomicBool,
    pages: Mutex<Vec<u64>>,
}

impl Dma {
    /// A device wrote, or is about to write, some or all of these bytes. More than it did is no harm.
    pub fn wrote(&self, at: u64, len: u64) {
        if len == 0 {
            return;
        }
        let mut pages = self.pages.lock().unwrap();
        for page in at >> 12..=at.saturating_add(len - 1) >> 12 {
            if pages.last() != Some(&page) {
                pages.push(page);
            }
        }
        self.any.store(true, Ordering::Release);
    }

    pub fn any(&self) -> bool {
        self.any.load(Ordering::Acquire)
    }

    /// The numbers of the pages, which are forgotten here.
    pub fn take(&self) -> Vec<u64> {
        let mut pages = self.pages.lock().unwrap();
        self.any.store(false, Ordering::Release);
        std::mem::take(&mut pages)
    }
}
