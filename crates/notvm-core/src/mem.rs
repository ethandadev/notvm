//! Guest RAM backed by an anonymous host mapping.

use notvm_hv::ffi::{HV_MEMORY_EXEC, HV_MEMORY_READ, HV_MEMORY_WRITE};
use std::sync::atomic::{fence, AtomicBool, Ordering};

const RWX: u64 = HV_MEMORY_READ | HV_MEMORY_WRITE | HV_MEMORY_EXEC;

pub struct GuestRam {
    ptr: *mut u8,
    /// Whether the virtual machine has it mapped at `base`.
    mapped: AtomicBool,
    pub base: u64,
    pub size: usize,
}

unsafe impl Send for GuestRam {}
unsafe impl Sync for GuestRam {}

impl GuestRam {
    pub fn new(base: u64, size: usize) -> GuestRam {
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
        GuestRam { ptr: ptr as *mut u8, mapped: AtomicBool::new(false), base, size }
    }

    /// Give the guest this memory, at `base`.
    pub fn map_into(&self, vm: &notvm_hv::Vm) -> Result<(), notvm_hv::HvError> {
        // SAFETY: the mapping lives as long as `self`, which the machine keeps for as long as it runs.
        unsafe { vm.map(self.ptr, self.base, self.size, RWX)? };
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
        assert!(self.contains(ipa, data.len()), "write outside guest RAM");
        let off = (ipa - self.base) as usize;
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
        assert!(self.contains(ipa, out.len()), "read outside guest RAM");
        let off = (ipa - self.base) as usize;
        unsafe { std::ptr::copy_nonoverlapping(self.ptr.add(off), out.as_mut_ptr(), out.len()) };
    }

    /// True if `[ipa, ipa+len)` lies fully inside RAM. The guest chooses both, so neither may overflow the sum.
    pub fn contains(&self, ipa: u64, len: usize) -> bool {
        let end = ipa.checked_sub(self.base).and_then(|off| (off as usize).checked_add(len));
        end.is_some_and(|end| end <= self.size)
    }

    /// The guest no longer wants what is in `[ipa, ipa+len)`: give the memory back to the Mac. The range reads as
    /// zeros afterwards, and takes memory again only when written. Only whole host pages inside it are released;
    /// returns how many bytes that was.
    ///
    /// vCPUs may keep running, but nothing may be using the range itself.
    pub fn release(&self, ipa: u64, len: usize) -> usize {
        if !self.contains(ipa, len) {
            return 0;
        }
        // SAFETY: always succeeds.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        let start = ((ipa - self.base) as usize).next_multiple_of(page);
        let end = ((ipa - self.base) as usize + len) / page * page;
        if start >= end {
            return 0;
        }
        let (at, len) = (self.base + start as u64, end - start);
        // The hypervisor holds on to pages it has mapped, so advising the kernel alone releases nothing: the range
        // is unmapped, replaced with fresh pages and mapped again.
        let mapped = self.mapped.load(Ordering::Acquire);
        // SAFETY: the guest is not using the range, and its other mappings are untouched.
        if mapped && unsafe { notvm_hv::ffi::hv_vm_unmap(at, len) } != 0 {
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
        // If it could not be replaced, the old pages are still there and go back as they were.
        // SAFETY: `host` is page-aligned memory of ours, `len` bytes long.
        if mapped && unsafe { notvm_hv::ffi::hv_vm_map(host.cast(), at, len, RWX) } != 0 {
            panic!("lost {len} bytes of guest memory at {at:#x}: the hypervisor would not map them again");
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
    fn read_write_roundtrip() {
        let ram = GuestRam::new(0x4000_0000, 1 << 20);
        ram.write(0x4000_1000, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(ram.read_u64(0x4000_1000), 0x0807_0605_0403_0201);
        assert!(ram.contains(0x4000_0000, 1 << 20));
        assert!(!ram.contains(0x4000_0000, (1 << 20) + 1));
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
