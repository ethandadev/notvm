//! Guest RAM backed by an anonymous host mapping.
//!
//! One block to the Mac. The guest may be shown the end of it again, low down, as a second bank: some boot loaders
//! (GRUB 2.16 among them) look for memory below 4 GiB.

use notvm_hv::ffi::{HV_MEMORY_EXEC, HV_MEMORY_READ, HV_MEMORY_WRITE};
use std::sync::atomic::{fence, AtomicBool, Ordering};

const RWX: u64 = HV_MEMORY_READ | HV_MEMORY_WRITE | HV_MEMORY_EXEC;

pub struct GuestRam {
    ptr: *mut u8,
    /// Whether the virtual machine has it mapped at `base`.
    mapped: AtomicBool,
    pub base: u64,
    /// All of it, both banks.
    pub size: usize,
    /// Where the second bank appears, and how much of the end of the block it is.
    low_base: u64,
    low: usize,
}

unsafe impl Send for GuestRam {}
unsafe impl Sync for GuestRam {}

/// How many times the hypervisor is asked to map a range it was given back, before it is left unmapped.
const MAP_TRIES: usize = 4;

/// Whether `attempt`, which returns 0 when it works, did within `tries` goes.
fn retried(tries: usize, mut attempt: impl FnMut() -> i32) -> bool {
    (0..tries).any(|_| attempt() == 0)
}

impl GuestRam {
    pub fn new(base: u64, size: usize) -> GuestRam {
        GuestRam::with_low(base, size, 0, 0)
    }

    /// `size` bytes, of which the last `low` appear at `low_base` rather than following the rest at `base`.
    pub fn with_low(base: u64, size: usize, low_base: u64, low: usize) -> GuestRam {
        assert!(low < size, "the low bank is part of the memory, not all of it");
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        assert!(ptr != libc::MAP_FAILED, "failed to allocate {size} bytes of guest RAM");
        GuestRam { ptr: ptr as *mut u8, mapped: AtomicBool::new(false), base, size, low_base, low }
    }

    /// Give the guest this memory, at `base`.
    pub fn map_into(&self, vm: &notvm_hv::Vm) -> Result<(), notvm_hv::HvError> {
        let mut at = 0;
        for (ipa, len) in self.banks() {
            if len > 0 {
                // SAFETY: the mapping lives as long as `self`, which the machine keeps for as long as it runs.
                unsafe { vm.map(self.ptr.add(at), ipa, len, RWX)? };
            }
            at += len;
        }
        self.mapped.store(true, Ordering::Release);
        Ok(())
    }

    pub fn host_ptr(&self) -> *mut u8 {
        self.ptr
    }

    /// All of it, as bytes.
    ///
    /// # Safety
    /// Nothing else may be touching it: the processors held and every device's own work stopped.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn bytes(&self) -> &mut [u8] {
        // SAFETY: the mapping is `size` bytes long and lives as long as `self`; the caller has it to itself.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.size) }
    }

    /// Copy `data` into guest physical address `ipa`.
    pub fn write(&self, ipa: u64, data: &[u8]) {
        let off = self.offset(ipa, data.len()).expect("write outside guest RAM");
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), self.ptr.add(off), data.len()) };
    }

    /// Write what tells the guest that something is ready for it: a status bit, a ring's index. Everything written
    /// (or read) before is made to happen first. The guest's processors are other processors to this thread, and ARM
    /// lets them see its writes in any order; without this one can find the flag and then read what was there before.
    pub fn publish(&self, ipa: u64, data: &[u8]) {
        fence(Ordering::Release);
        self.write(ipa, data);
    }

    /// Copy guest memory at `ipa` into `out`.
    pub fn read(&self, ipa: u64, out: &mut [u8]) {
        let off = self.offset(ipa, out.len()).expect("read outside guest RAM");
        unsafe { std::ptr::copy_nonoverlapping(self.ptr.add(off), out.as_mut_ptr(), out.len()) };
    }

    /// Where the guest sees memory: the main bank, then the low one, which may be empty. In this order they make up
    /// the block.
    pub fn banks(&self) -> [(u64, usize); 2] {
        [(self.base, self.size - self.low), (self.low_base, self.low)]
    }

    /// How far into the block `[ipa, ipa+len)` is, if all of it is in one bank. The guest chooses both, so neither may
    /// overflow a sum.
    fn offset(&self, ipa: u64, len: usize) -> Option<usize> {
        let mut before = 0;
        for (base, size) in self.banks() {
            let within = ipa.checked_sub(base).map(|off| off as usize);
            if let Some(off) = within.filter(|&off| off.checked_add(len).is_some_and(|end| end <= size)) {
                // An empty bank holds nothing, not even nothing at its base.
                if size > 0 {
                    return Some(before + off);
                }
            }
            before += size;
        }
        None
    }

    /// True if `[ipa, ipa+len)` lies fully inside RAM.
    pub fn contains(&self, ipa: u64, len: usize) -> bool {
        self.offset(ipa, len).is_some()
    }

    /// The Mac's address of `[ipa, ipa+len)`, for handing guest memory to something that reads it in place.
    pub fn host_at(&self, ipa: u64, len: usize) -> Option<*mut u8> {
        // SAFETY: `offset` only gives places inside the mapping.
        self.offset(ipa, len).map(|off| unsafe { self.ptr.add(off) })
    }

    /// The guest no longer wants what is in `[ipa, ipa+len)`: give the memory back to the Mac. The range reads as
    /// zeros afterwards, and takes memory again only when written. Only whole host pages inside it are released;
    /// returns how many bytes that was.
    ///
    /// vCPUs may keep running, but nothing may be using the range itself.
    pub fn release(&self, ipa: u64, len: usize) -> usize {
        self.release_with(
            ipa,
            len,
            // SAFETY: the range is not in use, as `release` says.
            &|at, len| unsafe { notvm_hv::ffi::hv_vm_unmap(at, len) },
            // SAFETY: `host` is our own memory, page-aligned and `len` long.
            &|host, at, len| unsafe { notvm_hv::ffi::hv_vm_map(host.cast(), at, len, RWX) },
            &|what| {
                eprintln!("notvm: {what}");
                std::process::abort()
            },
        )
    }

    /// [`GuestRam::release`] with the hypervisor's unmapping and mapping, and what is done when the machine cannot go
    /// on, given. `fatal` does not return.
    fn release_with(
        &self,
        ipa: u64,
        len: usize,
        unmap: &dyn Fn(u64, usize) -> i32,
        map: &dyn Fn(*mut u8, u64, usize) -> i32,
        fatal: &dyn Fn(&str),
    ) -> usize {
        let Some(off) = self.offset(ipa, len) else {
            return 0;
        };
        // SAFETY: always succeeds.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        let start = off.next_multiple_of(page);
        let end = (off + len) / page * page;
        if start >= end {
            return 0;
        }
        let (at, len) = (ipa + (start - off) as u64, end - start);
        // The hypervisor holds on to pages it has mapped, so advising the kernel alone releases nothing: the range
        // is unmapped, replaced with fresh pages and mapped again.
        let mapped = self.mapped.load(Ordering::Acquire);
        if mapped && unmap(at, len) != 0 {
            return 0;
        }
        // SAFETY: a page-aligned range inside our own mapping, replaced in one step by an equivalent one.
        let host = unsafe { self.ptr.add(start) };
        let fresh = unsafe {
            libc::mmap(
                host.cast(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_NORESERVE | libc::MAP_FIXED,
                -1,
                0,
            )
        };
        // The hypervisor is asked again before it is given up on. Guest memory it will not map is memory the guest
        // would fault on for good, so the machine ends here rather than go on with a hole in its RAM.
        if mapped && !retried(MAP_TRIES, || map(host, at, len)) {
            fatal(&format!("the hypervisor would not map {len} bytes of guest memory at {at:#x} again: stopping"));
        }
        if fresh == libc::MAP_FAILED {
            0
        } else {
            len
        }
    }

    pub fn read_u64(&self, ipa: u64) -> u64 {
        let mut b = [0u8; 8];
        self.read(ipa, &mut b);
        u64::from_le_bytes(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_the_hypervisor_will_not_map_is_left_alone_not_fatal() {
        let mut calls = 0;
        assert!(retried(4, || {
            calls += 1;
            if calls < 3 {
                1
            } else {
                0
            }
        }));
        assert_eq!(calls, 3);
        calls = 0;
        assert!(!retried(4, || {
            calls += 1;
            1
        }));
        assert_eq!(calls, 4);
        // And release on memory that is not mapped into any machine keeps what it did, with no panic.
        let ram = GuestRam::new(0x4000_0000, 1 << 20);
        ram.write(0x4000_0000, &[7; 8]);
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        assert_eq!(ram.release(0x4000_0000, page * 2), page * 2);
        assert_eq!(ram.read_u64(0x4000_0000), 0);
        // Outside memory: nothing released.
        assert_eq!(ram.release(0, page), 0);
        assert_eq!(ram.release(0x4000_0000, usize::MAX), 0);
    }

    #[test]
    fn read_write_roundtrip() {
        let ram = GuestRam::new(0x4000_0000, 1 << 20);
        ram.write(0x4000_1000, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(ram.read_u64(0x4000_1000), 0x0807_0605_0403_0201);
        assert!(ram.contains(0x4000_0000, 1 << 20));
        assert!(!ram.contains(0x4000_0000, (1 << 20) + 1));
    }

    #[test]
    fn a_low_bank_is_the_end_of_the_same_memory() {
        let (high, low) = (0x8_0000_0000, 0x5000_0000);
        let ram = GuestRam::with_low(high, 1 << 20, low, 1 << 18);
        assert_eq!(ram.banks(), [(high, (1 << 20) - (1 << 18)), (low, 1 << 18)]);
        ram.write(low + 8, &[5; 8]);
        // SAFETY: nothing else has this memory.
        assert_eq!(unsafe { ram.bytes() }[(1 << 20) - (1 << 18) + 8], 5);
        assert!(ram.contains(low, 1 << 18));
        assert!(ram.contains(high, (1 << 20) - (1 << 18)));
        // Neither bank runs on into the other, or past itself.
        assert!(!ram.contains(high, (1 << 20) - (1 << 18) + 1));
        assert!(!ram.contains(low, (1 << 18) + 1));
        assert!(!ram.contains(low - 1, 2));
        assert!(!ram.contains(u64::MAX, 2));
        assert!(ram.host_at(low, 8).is_some() && ram.host_at(low + (1 << 18), 1).is_none());
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        assert_eq!(ram.release(low, page), page);
        assert_eq!(ram.read_u64(low + 8), 0);
    }

    #[test]
    #[should_panic(expected = "would not map")]
    fn guest_memory_the_hypervisor_will_not_map_again_ends_the_machine() {
        let ram = GuestRam::new(0x4000_0000, 1 << 20);
        ram.mapped.store(true, Ordering::Release);
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        let tries = std::cell::Cell::new(0);
        let fatal = |what: &str| panic!("{what}");
        ram.release_with(
            0x4000_0000,
            page,
            &|_, _| 0,
            &|_, _, _| {
                tries.set(tries.get() + 1);
                -1
            },
            &fatal,
        );
    }

    #[test]
    fn a_map_that_works_on_a_retry_is_not_fatal() {
        let ram = GuestRam::new(0x4000_0000, 1 << 20);
        ram.mapped.store(true, Ordering::Release);
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        let tries = std::cell::Cell::new(0);
        let released = ram.release_with(
            0x4000_0000,
            page,
            &|_, _| 0,
            &|_, _, _| {
                tries.set(tries.get() + 1);
                if tries.get() < 3 {
                    -1
                } else {
                    0
                }
            },
            &|what| panic!("{what}"),
        );
        assert_eq!((released, tries.get()), (page, 3));
    }

    #[test]
    fn releases_only_whole_pages_inside_the_range() {
        let ram = GuestRam::new(0x4000_0000, 1 << 20);
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        let second = 0x4000_0000 + page as u64;
        ram.write(0x4000_0000, &[7; 16]);
        ram.write(second, &[8; 8]);
        assert_eq!(ram.release(0x4000_0000 + 16, page), 0);
        assert_eq!(ram.release(0x4000_0000 + (1 << 20) - page as u64, 2 * page), 0);
        assert_eq!(ram.release(0x4000_0000 + 16, 2 * page), page);
        assert_eq!(ram.read_u64(0x4000_0000), 0x0707_0707_0707_0707);
        assert_eq!(ram.read_u64(second), 0);
        ram.write(second, &[9; 8]);
        assert_eq!(ram.read_u64(second), 0x0909_0909_0909_0909);
    }

    #[test]
    fn hostile_addresses_do_not_wrap_around() {
        let ram = GuestRam::new(0x4000_0000, 1 << 20);
        assert!(!ram.contains(u64::MAX, 2));
        assert!(!ram.contains(u64::MAX, usize::MAX));
        assert!(!ram.contains(0x4000_0001, usize::MAX));
        assert!(!ram.contains(0x4000_0000 - 8, 16));
    }
}
