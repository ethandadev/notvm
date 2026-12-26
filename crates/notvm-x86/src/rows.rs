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

/// All the rows, at an address that stays.
pub struct Rows(Box<[Row]>);

impl Rows {
    pub fn new() -> Rows {
        Rows(vec![Row::NONE; ROWS].into_boxed_slice())
    }

    pub fn as_ptr(&self) -> *const Row {
        self.0.as_ptr()
    }
}

impl Default for Rows {
    fn default() -> Rows {
        Rows::new()
    }
}
