//! Running code that looks in rows: a `MAP_JIT` area, the glue, and everything a [`Context`] points at.
//! The guest's two pages of data lie somewhere else in the process, wherever the test puts them.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

use notvm_x86::rows::{Row, ROWS};
use notvm_xlate::{glue, Context, Jump, Site, JUMPS};

use super::{Random, DATA, REGION};

extern "C" {
    fn sys_icache_invalidate(start: *mut c_void, len: usize);
}

const AREA: usize = 1 << 20;
/// Where code goes, past the glue.
const CODE_AT: usize = 8192;
/// Host pages that a guest's page may be put in.
const SLOTS: usize = 64;
pub const PAGE: u64 = 4096;
/// The guest's pages that the data lies in: [`DATA`] starts half way into the first.
pub const PAGES: [u64; 2] = [DATA & !(PAGE - 1), (DATA & !(PAGE - 1)) + PAGE];
const HALF: usize = REGION / 2;

/// A [`Context`] and what the helper needs, which gets a pointer to the context.
#[repr(C)]
pub struct Entry {
    pub context: Context,
    pub help: Help,
}

/// What the helper does, and what it saw.
pub struct Help {
    rows: *mut Row,
    signals: *const AtomicU32,
    /// Where each of [`PAGES`] is in the process.
    pub at: [u64; 2],
    pub random: Random,
    /// It refuses one lookup in so many, and every one over two pages; zero: none but those.
    pub refuse_one_in: u64,
    /// The sites of the code that runs, and where that code starts.
    pub sites: Vec<Site>,
    pub code: u64,
    /// Bits it raises in the signals when it is asked.
    pub raise: u32,
    pub asked: u32,
    /// Lookups of an access over two pages.
    pub over_pages: u32,
    /// It answered this run with a refusal.
    pub refused: bool,
    /// What it saw that no lookup should ask.
    pub wrong: Option<String>,
}

/// Change everything a call may change, so that what the miss does not keep is noticed.
fn clobber() {
    // SAFETY: only registers, all of them named.
    unsafe {
        std::arch::asm!(
            ".irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31",
            "movi v\\n\\().16b, #0xa5",
            ".endr",
            "mov x0, #-1",
            ".irp n,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17",
            "mov x\\n, x0",
            ".endr",
            "cmp x0, #1",
            clobber_abi("C"),
            out("v8") _, out("v9") _, out("v10") _, out("v11") _,
            out("v12") _, out("v13") _, out("v14") _, out("v15") _,
        );
    }
}

extern "C" fn helper(context: *mut Context, site: u64, linear: u64) -> u64 {
    // SAFETY: the context is the first field of the Entry that was entered, which nothing else touches
    // while the code runs.
    let entry = unsafe { &mut *context.cast::<Entry>() };
    let help = &mut entry.help;
    help.asked += 1;
    clobber();
    // SAFETY: the signals of the host that entered.
    unsafe { &*help.signals }.fetch_or(help.raise, Ordering::Relaxed);
    let word = site.wrapping_sub(help.code) / 4;
    let Some(site) = help.sites.iter().find(|s| u64::from(s.word) == word) else {
        help.wrong = Some(format!("no site at word {word}"));
        help.refused = true;
        return 1;
    };
    let page = linear & !(PAGE - 1);
    let Some(n) = PAGES.iter().position(|&p| p == page) else {
        help.wrong = Some(format!("a lookup of {linear:#x}, which is not the data"));
        help.refused = true;
        return 1;
    };
    let over = linear % PAGE + u64::from(site.size) > PAGE;
    help.over_pages += u32::from(over);
    if over || help.refuse_one_in != 0 && help.random.one_in(help.refuse_one_in) {
        help.refused = true;
        return 1;
    }
    let offset = help.at[n].wrapping_sub(page);
    let write = site.why != notvm_x86::Access::Read || help.random.one_in(2);
    let row = Row { read: page, write: if write { page } else { Row::NO }, fetch: Row::NO, offset };
    // SAFETY: inside the host's rows.
    unsafe { help.rows.add(index(page)).write(row) };
    // Now and then the other page's row goes, as when two pages share one.
    if help.random.one_in(8) {
        // SAFETY: the same.
        unsafe { help.rows.add(index(PAGES[n ^ 1])).write(Row::NONE) };
    }
    0
}

pub fn index(linear: u64) -> usize {
    (linear / PAGE) as usize % ROWS
}

pub struct Host {
    area: *mut u32,
    /// Bytes of it in use.
    used: usize,
    enter: usize,
    leave: usize,
    miss: usize,
    settle: usize,
    slots: *mut u8,
    pub rows: Box<[Row]>,
    pub jumps: Box<[Jump]>,
    pub signals: Box<AtomicU32>,
}

fn map(len: usize, protection: i32, flags: i32) -> *mut c_void {
    // SAFETY: an anonymous mapping wherever there is room.
    let p =
        unsafe { libc::mmap(std::ptr::null_mut(), len, protection, flags | libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0) };
    assert_ne!(p, libc::MAP_FAILED, "mmap of {len:#x}");
    p
}

impl Host {
    pub fn new() -> Host {
        let area = map(AREA, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC, libc::MAP_JIT).cast::<u32>();
        let slots = map(SLOTS * PAGE as usize, libc::PROT_READ | libc::PROT_WRITE, 0).cast::<u8>();
        let glue = glue();
        assert!(4 * glue.words.len() <= CODE_AT);
        let mut host = Host {
            area,
            used: CODE_AT,
            enter: glue.enter,
            leave: glue.leave,
            miss: glue.miss.expect("a miss"),
            settle: glue.settle,
            slots,
            rows: vec![Row::NONE; ROWS].into_boxed_slice(),
            jumps: vec![Jump::default(); JUMPS].into_boxed_slice(),
            signals: Box::default(),
        };
        host.write(0, &glue.words);
        host
    }

    fn write(&mut self, at: usize, words: &[u32]) {
        assert!(at + 4 * words.len() <= AREA);
        // SAFETY: inside the area, which this thread makes writable only while it copies.
        unsafe {
            let to = self.area.byte_add(at);
            libc::pthread_jit_write_protect_np(0);
            std::ptr::copy_nonoverlapping(words.as_ptr(), to, words.len());
            libc::pthread_jit_write_protect_np(1);
            sys_icache_invalidate(to.cast(), 4 * words.len());
        }
    }

    /// Forget all code but the glue.
    pub fn clear(&mut self) {
        self.used = CODE_AT;
    }

    /// Put code after what is there, and say where it starts.
    pub fn place(&mut self, words: &[u32]) -> u64 {
        let at = self.used;
        self.write(at, words);
        self.used += 4 * words.len();
        self.area as u64 + at as u64
    }

    fn word_at(&self, address: u64) -> usize {
        let at = (address - self.area as u64) as usize;
        assert!(at >= CODE_AT && at < self.used && at.is_multiple_of(4));
        at
    }

    pub fn word(&self, address: u64) -> u32 {
        // SAFETY: a word of code placed before.
        unsafe { self.area.byte_add(self.word_at(address)).read() }
    }

    /// Change one word of code, as a link is made and undone.
    pub fn patch(&mut self, address: u64, word: u32) {
        let at = self.word_at(address);
        self.write(at, &[word]);
    }

    /// Put the guest's two pages in two places of the process, chosen by `random`.
    pub fn scatter(&mut self, random: &mut Random) -> [u64; 2] {
        let first = random.below(SLOTS as u64);
        let second = (first + 1 + random.below(SLOTS as u64 - 1)) % SLOTS as u64;
        [first, second].map(|slot| self.slots as u64 + slot * PAGE)
    }

    /// The bytes of the region in the two pages at `at`.
    fn halves(&mut self, at: [u64; 2]) -> [&mut [u8]; 2] {
        for page in at {
            assert!(page >= self.slots as u64 && page < self.slots as u64 + SLOTS as u64 * PAGE);
        }
        assert_ne!(at[0], at[1]);
        // SAFETY: two different pages of the slots, mapped above and named only through this `Host`.
        unsafe {
            [
                std::slice::from_raw_parts_mut((at[0] as *mut u8).add(PAGE as usize - HALF), HALF),
                std::slice::from_raw_parts_mut(at[1] as *mut u8, HALF),
            ]
        }
    }

    pub fn put_data(&mut self, at: [u64; 2], data: &[u8]) {
        let [low, high] = self.halves(at);
        low.copy_from_slice(&data[..HALF]);
        high.copy_from_slice(&data[HALF..]);
    }

    pub fn data_is(&mut self, at: [u64; 2], data: &[u8]) -> bool {
        let [low, high] = self.halves(at);
        low == &data[..HALF] && high == &data[HALF..]
    }

    /// An entry with every pointer set, the pages at `at` and no row for them.
    pub fn entry(&mut self, at: [u64; 2], seed: u64) -> Box<Entry> {
        let rows = self.rows.as_mut_ptr();
        let context = Context {
            left: 1 << 40,
            rows: rows as u64,
            jumps: self.jumps.as_ptr() as u64,
            signals: self.signals.as_ptr() as u64,
            mask: !0,
            miss: self.area as u64 + self.miss as u64,
            leave: self.area as u64 + self.leave as u64,
            settle: self.area as u64 + self.settle as u64,
            helper: helper as *const () as u64,
            ..Context::default()
        };
        let help = Help {
            rows,
            signals: &*self.signals,
            at,
            random: Random::new(seed),
            refuse_one_in: 0,
            sites: Vec::new(),
            code: 0,
            raise: 0,
            asked: 0,
            over_pages: 0,
            refused: false,
            wrong: None,
        };
        Box::new(Entry { context, help })
    }

    /// Enter the code at `code`, which was placed here.
    pub fn run(&mut self, code: u64, entry: &mut Entry) {
        self.word_at(code);
        let pointer: *mut Entry = entry;
        // SAFETY: the glue and the code were written here. The code is what the translator made, its
        // context points at rows that lead only into this host's slots, and the helper gets the context.
        unsafe {
            let enter: extern "C" fn(*mut Entry, u64) = std::mem::transmute(self.area.byte_add(self.enter));
            enter(pointer, code);
        }
    }
}
