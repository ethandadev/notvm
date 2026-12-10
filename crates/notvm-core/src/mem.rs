//! Guest RAM backed by an anonymous host mapping.

pub struct GuestRam {
    ptr: *mut u8,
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
        GuestRam { ptr: ptr as *mut u8, base, size }
    }

    pub fn host_ptr(&self) -> *mut u8 {
        self.ptr
    }

    /// Copy `data` into guest physical address `ipa`.
    pub fn write(&self, ipa: u64, data: &[u8]) {
        assert!(self.contains(ipa, data.len()), "write outside guest RAM");
        let off = (ipa - self.base) as usize;
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), self.ptr.add(off), data.len()) };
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
    fn hostile_addresses_do_not_wrap_around() {
        let ram = GuestRam::new(0x4000_0000, 1 << 20);
        assert!(!ram.contains(u64::MAX, 2));
        assert!(!ram.contains(u64::MAX, usize::MAX));
        assert!(!ram.contains(0x4000_0001, usize::MAX));
        assert!(!ram.contains(0x4000_0000 - 8, 16));
    }
}
