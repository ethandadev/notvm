//! The table in which translated code that runs in the process itself looks up the guest's addresses.
//!
//! It is the [`Mmu`](crate::Mmu)'s TLB again, in a form that a few arm64 instructions can read: a row
//! answers for an access only while the TLB would answer the same without looking at the tables. So the row
//! of a page goes when the TLB forgets or replaces the page's entry, and an engine that uses rows sees the
//! same stale translations as one that does not.

use alloc::boxed::Box;
use alloc::vec;

/// One for each entry of the TLB; a page's row is its number modulo this.
pub const ROWS: usize = crate::mmu::TLB_ENTRIES;

/// What is known of one page of linear addresses. Translated code depends on this layout.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    /// The linear address of the page if a read of it may go straight to memory, else [`Row::NO`].
    pub read: u64,
    /// The same for a write, and for a read whose value is written back: the page is writable and dirty,
    /// and no code is kept from it.
    pub write: u64,
    /// The same for fetching from it.
    pub fetch: u64,
    /// What to add to a linear address in the page, wrapping, for where the byte is in this process.
    pub offset: u64,
}

impl Row {
    /// No page: it is not a multiple of 4096.
    pub const NO: u64 = 1;
    pub const NONE: Row = Row { read: Row::NO, write: Row::NO, fetch: Row::NO, offset: 0 };
}

/// How many sets of rows there are: user mode, supervisor mode, and supervisor mode with SMAP put aside by
/// AC. A program that goes into the kernel and back so keeps its rows.
const SETS: usize = 3;

/// The rows of every set, each set at an address that stays.
pub struct Rows {
    rows: Box<[Row]>,
    /// What each set was filled under, of what decides what the TLB answers; `NONE_YET` before.
    under: [u64; SETS],
    /// Whether any row was ever asked for. Until then there is nothing to clear.
    live: bool,
}

const NONE_YET: u64 = u64::MAX;

impl Rows {
    pub fn new() -> Rows {
        Rows { rows: vec![Row::NONE; SETS * ROWS].into_boxed_slice(), under: [NONE_YET; SETS], live: false }
    }

    /// The set `set`, emptied first if it was filled under something else than `under`, which is not
    /// `u64::MAX`.
    pub(crate) fn select(&mut self, set: usize, under: u64) -> &mut [Row] {
        self.live = true;
        let rows = &mut self.rows[set * ROWS..][..ROWS];
        if self.under[set] != under {
            self.under[set] = under;
            rows.fill(Row::NONE);
        }
        rows
    }

    /// The TLB's entry `slot` went or changed.
    #[inline]
    pub(crate) fn clear(&mut self, slot: usize) {
        if self.live {
            for set in 0..SETS {
                self.rows[set * ROWS + slot] = Row::NONE;
            }
        }
    }

    pub(crate) fn clear_all(&mut self) {
        if self.live {
            self.rows.fill(Row::NONE);
        }
    }

    /// No row may write to the page at `host` any more.
    pub(crate) fn protect(&mut self, host: u64) {
        for row in &mut self.rows {
            if row.write != Row::NO && row.write.wrapping_add(row.offset) == host {
                row.write = Row::NO;
            }
        }
    }
}

impl Default for Rows {
    fn default() -> Rows {
        Rows::new()
    }
}
