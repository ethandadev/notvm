//! Safe wrappers around Hypervisor.framework.
pub mod ffi;

use ffi::*;
use std::fmt;

#[derive(Debug)]
pub struct HvError(pub i32, pub &'static str);

impl fmt::Display for HvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed: 0x{:08x}", self.1, self.0 as u32)
    }
}
impl std::error::Error for HvError {}

fn check(r: hv_return_t, what: &'static str) -> Result<(), HvError> {
    if r == HV_SUCCESS { Ok(()) } else { Err(HvError(r, what)) }
}

/// One VM per process (a Hypervisor.framework limitation).
pub struct Vm;

impl Vm {
    pub fn new() -> Result<Vm, HvError> {
        check(unsafe { hv_vm_create(std::ptr::null_mut()) }, "hv_vm_create")?;
        Ok(Vm)
    }

    /// Map host memory into the guest physical address space.
    ///
    /// # Safety
    /// `host` must stay valid and page-aligned for `size` bytes while mapped.
    pub unsafe fn map(&self, host: *mut u8, ipa: u64, size: usize, flags: u64) -> Result<(), HvError> {
        check(hv_vm_map(host as *mut _, ipa, size, flags), "hv_vm_map")
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        unsafe { hv_vm_destroy() };
    }
}

pub struct Vcpu {
    id: hv_vcpu_t,
    exit: *mut hv_vcpu_exit_t,
}

/// vCPUs are created and run on a single thread; the handle is moved there once.
unsafe impl Send for Vcpu {}

impl Vcpu {
    pub fn new() -> Result<Vcpu, HvError> {
        let mut id = 0;
        let mut exit = std::ptr::null_mut();
        check(unsafe { hv_vcpu_create(&mut id, &mut exit, std::ptr::null_mut()) }, "hv_vcpu_create")?;
        Ok(Vcpu { id, exit })
    }

    pub fn set_reg(&self, reg: u32, val: u64) -> Result<(), HvError> {
        check(unsafe { hv_vcpu_set_reg(self.id, reg, val) }, "hv_vcpu_set_reg")
    }

    pub fn get_reg(&self, reg: u32) -> Result<u64, HvError> {
        let mut v = 0;
        check(unsafe { hv_vcpu_get_reg(self.id, reg, &mut v) }, "hv_vcpu_get_reg")?;
        Ok(v)
    }

    /// Run until the next VM exit and return it.
    pub fn run(&self) -> Result<hv_vcpu_exit_t, HvError> {
        check(unsafe { hv_vcpu_run(self.id) }, "hv_vcpu_run")?;
        Ok(unsafe { *self.exit })
    }
}

impl Drop for Vcpu {
    fn drop(&mut self) {
        unsafe { hv_vcpu_destroy(self.id) };
    }
}
