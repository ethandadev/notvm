//! Running translated code on this Mac: a `MAP_JIT` area, the guest's data at its own address, and
//! a stub that loads the guest's registers, calls the code and stores them.

use std::ffi::c_void;
use std::mem::offset_of;

use notvm_xlate::arm64::asm::*;
use notvm_xlate::{Context, Site};

use super::{DATA, REGION};

extern "C" {
    fn sys_icache_invalidate(start: *mut c_void, len: usize);
}

const AREA: usize = 1 << 20;
/// Where the code goes, past the stub.
const CODE_AT: usize = 512;

/// A [`Context`] and, past it, what a cut block leaves behind for its fault table to be read.
#[repr(C)]
#[derive(Default)]
pub struct Entry {
    pub context: Context,
    pub saved: u64,
    pub nzcv: u64,
    pub result: u64,
    pub operands: u64,
}

pub struct Host {
    area: *mut u32,
    pub data: &'static mut [u8],
}

fn stub() -> Vec<u32> {
    let mut a = Asm::new();
    let kept = [(X29, X30), (X19, X20), (X21, X22), (X23, X24), (X25, X26), (X27, X28)];
    a.stp(Size::X, X29, X30, PairAddr::pre(SP, -96)).unwrap();
    for (n, (x, y)) in kept.into_iter().enumerate().skip(1) {
        a.stp(Size::X, x, y, PairAddr::off(SP, 16 * n as i64)).unwrap();
    }
    a.mov(Size::X, X28, X0);
    a.mov(Size::X, X17, X1);
    let guest = [(X0, X1), (X2, X3), (X4, X5), (X6, X7), (X8, X9), (X10, X11), (X12, X13), (X14, X15)];
    for (n, (x, y)) in guest.into_iter().enumerate() {
        a.ldp(Size::X, x, y, PairAddr::off(X28, 16 * n as i64)).unwrap();
    }
    a.blr(X17);
    for (n, (x, y)) in guest.into_iter().enumerate() {
        a.stp(Size::X, x, y, PairAddr::off(X28, 16 * n as i64)).unwrap();
    }
    for (n, (x, y)) in kept.into_iter().enumerate().skip(1) {
        a.ldp(Size::X, x, y, PairAddr::off(SP, 16 * n as i64)).unwrap();
    }
    a.ldp(Size::X, X29, X30, PairAddr::post(SP, 96)).unwrap();
    a.ret(X30);
    a.finish().unwrap()
}

/// The code with the word at `site` made a jump to a tail that keeps the registers the flags are in.
fn cut(words: &[u32], site: &Site) -> Vec<u32> {
    let mut words = words.to_vec();
    let at = site.word as usize;
    words[at] = branch_word(false, 4 * (words.len() - at) as i64).unwrap();
    let mut a = Asm::new();
    let into = |offset: usize| Addr::off(X28, offset as i64);
    a.str(Width::X, X19, into(offset_of!(Entry, saved))).unwrap();
    a.mrs(X16, SysReg::NZCV).unwrap();
    a.str(Width::X, X16, into(offset_of!(Entry, nzcv))).unwrap();
    a.str(Width::X, X20, into(offset_of!(Entry, result))).unwrap();
    a.str(Width::X, X21, into(offset_of!(Entry, operands))).unwrap();
    a.ret(X30);
    words.extend(a.finish().unwrap());
    words
}

fn map(at: usize, len: usize, protection: i32, flags: i32) -> *mut c_void {
    // SAFETY: an anonymous mapping; with MAP_FIXED, at an address nothing else of this test uses.
    let p =
        unsafe { libc::mmap(at as *mut c_void, len, protection, flags | libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0) };
    assert_ne!(p, libc::MAP_FAILED, "mmap of {len:#x} at {at:#x}");
    p
}

impl Host {
    pub fn new() -> Host {
        let all = libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC;
        let area = map(0, AREA, all, libc::MAP_JIT).cast::<u32>();
        let data = map(DATA as usize, REGION, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_FIXED);
        assert_eq!(data as u64, DATA);
        // SAFETY: REGION bytes mapped above, never unmapped, and only this `Host` names them.
        let data = unsafe { std::slice::from_raw_parts_mut(data.cast::<u8>(), REGION) };
        let mut host = Host { area, data };
        host.place(0, &stub());
        host
    }

    fn place(&mut self, at: usize, words: &[u32]) {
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

    pub fn run(&mut self, words: &[u32], entry: &mut Entry) {
        self.place(CODE_AT, words);
        // SAFETY: the stub and the code were just written there. The code is what the translator
        // made for a block whose memory operands lie in `data`, as the interpreter's run showed.
        unsafe {
            let enter: extern "C" fn(*mut Entry, *const u32) = std::mem::transmute(self.area);
            enter(entry, self.area.byte_add(CODE_AT));
        }
    }

    /// Run up to the word that may fault and no further.
    pub fn run_to(&mut self, words: &[u32], site: &Site, entry: &mut Entry) {
        self.run(&cut(words, site), entry);
    }
}
