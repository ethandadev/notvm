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
        let off = (ipa - self.base) as usize;
        assert!(off + data.len() <= self.size, "write outside guest RAM");
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), self.ptr.add(off), data.len()) };
    }
}
