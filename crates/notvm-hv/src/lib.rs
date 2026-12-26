//! Safe wrappers around Hypervisor.framework.
pub mod ffi;
pub mod state;

use ffi::*;
use std::ffi::c_void;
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
    if r == HV_SUCCESS {
        Ok(())
    } else {
        Err(HvError(r, what))
    }
}

/// The most processors the hypervisor gives one machine on this Mac.
pub fn max_vcpu_count() -> Result<u32, HvError> {
    let mut count = 0;
    // SAFETY: it writes one number.
    check(unsafe { hv_vm_get_max_vcpu_count(&mut count) }, "hv_vm_get_max_vcpu_count")?;
    Ok(count)
}

/// Whether this Mac can give a machine the hypervisor's exception level (nested virtualization): Apple's M3 and
/// newer, on macOS 15 or later.
pub fn el2_supported() -> Result<bool, HvError> {
    let mut supported = false;
    // SAFETY: it writes one flag.
    check(unsafe { hv_vm_config_get_el2_supported(&mut supported) }, "hv_vm_config_get_el2_supported")?;
    Ok(supported)
}

/// One VM per process (a Hypervisor.framework limitation).
pub struct Vm;

impl Vm {
    pub fn new() -> Result<Vm, HvError> {
        check(unsafe { hv_vm_create(std::ptr::null_mut()) }, "hv_vm_create")?;
        Ok(Vm)
    }

    /// A machine made as asked. With `fine` its memory is mapped in 4 KiB pieces, not the Mac's 16 KiB, so that
    /// graphics memory can be put wherever the guest asks: that needs macOS 26, and the calls are looked up so that
    /// older systems still start notvm. With `el2` its processors have the hypervisor's exception level, so that the
    /// guest can run machines of its own (see [`el2_supported`]).
    pub fn configured(fine: bool, el2: bool) -> Result<Vm, HvError> {
        type SetGranule = unsafe extern "C" fn(*mut c_void, u32) -> hv_return_t;
        if !fine && !el2 {
            return Vm::new();
        }
        // SAFETY: the object is a new configuration, and the looked up name has its documented signature.
        unsafe {
            let config = hv_vm_config_create();
            if fine {
                let set = libc::dlsym(libc::RTLD_DEFAULT, c"hv_vm_config_set_ipa_granule".as_ptr());
                if set.is_null() {
                    return Err(HvError(-1, "4 KiB pages (macOS 26 or later)"));
                }
                const GRANULE_4KB: u32 = 0;
                check(std::mem::transmute::<*mut c_void, SetGranule>(set)(config, GRANULE_4KB), "4 KiB pages")?;
            }
            if el2 {
                check(hv_vm_config_set_el2_enabled(config, true), "hv_vm_config_set_el2_enabled")?;
            }
            check(hv_vm_create(config), "hv_vm_create")?;
        }
        Ok(Vm)
    }

    /// Map host memory into the guest physical address space.
    ///
    /// # Safety
    /// `host` must stay valid and page-aligned for `size` bytes while mapped.
    pub unsafe fn map(&self, host: *mut u8, ipa: u64, size: usize, flags: u64) -> Result<(), HvError> {
        check(hv_vm_map(host as *mut _, ipa, size, flags), "hv_vm_map")
    }

    /// Take memory out of the guest physical address space again, so that accesses to it trap.
    pub fn unmap(&self, ipa: u64, size: usize) -> Result<(), HvError> {
        check(unsafe { hv_vm_unmap(ipa, size) }, "hv_vm_unmap")
    }
}

/// Put memory into the running machine's address space from any thread, as device memory windows need.
///
/// # Safety
/// As `Vm::map`.
pub unsafe fn map_memory(host: *mut u8, ipa: u64, size: usize, flags: u64) -> Result<(), HvError> {
    check(unsafe { hv_vm_map(host as *mut _, ipa, size, flags) }, "hv_vm_map")
}

pub fn unmap_memory(ipa: u64, size: usize) -> Result<(), HvError> {
    check(unsafe { hv_vm_unmap(ipa, size) }, "hv_vm_unmap")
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
    /// What is taken from the host's counter to make the guest's virtual one.
    pub fn set_vtimer_offset(&self, offset: u64) -> Result<(), HvError> {
        // SAFETY: our own vCPU, on the thread that owns it.
        check(unsafe { hv_vcpu_set_vtimer_offset(self.id, offset) }, "hv_vcpu_set_vtimer_offset")
    }

    pub fn run(&self) -> Result<hv_vcpu_exit_t, HvError> {
        check(unsafe { hv_vcpu_run(self.id) }, "hv_vcpu_run")?;
        Ok(unsafe { *self.exit })
    }
}

impl Vcpu {
    /// Opaque HVF vCPU id (for `request_exit` from another thread).
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Force the given vCPU out of `run` with a `CANCELED` exit. Safe to call from any thread.
    pub fn request_exit(id: u64) {
        unsafe { hv_vcpus_exit(&id, 1) };
    }
}

impl Drop for Vcpu {
    fn drop(&mut self) {
        unsafe { hv_vcpu_destroy(self.id) };
    }
}

impl Vcpu {
    pub fn get_sys_reg(&self, reg: u16) -> Result<u64, HvError> {
        let mut v = 0u64;
        check(unsafe { hv_vcpu_get_sys_reg(self.id, reg, &mut v) }, "hv_vcpu_get_sys_reg")?;
        Ok(v)
    }

    pub fn set_sys_reg(&self, reg: u16, val: u64) -> Result<(), HvError> {
        check(unsafe { hv_vcpu_set_sys_reg(self.id, reg, val) }, "hv_vcpu_set_sys_reg")
    }

    /// Whether the guest's debug exceptions (breakpoint instructions, single steps, hardware breakpoints and
    /// watchpoints) come out of `run` rather than going to the guest, as a debugger attached from outside needs.
    pub fn set_trap_debug_exceptions(&self, on: bool) -> Result<(), HvError> {
        // SAFETY: our own vCPU, on the thread that owns it.
        check(unsafe { hv_vcpu_set_trap_debug_exceptions(self.id, on) }, "hv_vcpu_set_trap_debug_exceptions")
    }

    /// Whether the guest's accesses to the debug registers (the breakpoint and watchpoint ones, and MDSCR_EL1) exit
    /// rather than reaching them, so that it cannot change what a debugger outside has put there.
    pub fn set_trap_debug_reg_accesses(&self, on: bool) -> Result<(), HvError> {
        // SAFETY: our own vCPU, on the thread that owns it.
        check(unsafe { hv_vcpu_set_trap_debug_reg_accesses(self.id, on) }, "hv_vcpu_set_trap_debug_reg_accesses")
    }
}

/// In-kernel GICv3. Must be created after the VM and before any vCPU.
pub struct Gic {
    pub dist_size: usize,
    pub redist_size: usize,
}

impl Gic {
    /// `messages` is where the message frame goes, with the first interrupt number and the count it serves.
    pub fn new(dist_base: u64, redist_base: u64, messages: (u64, u32, u32)) -> Result<Gic, HvError> {
        unsafe {
            let cfg = hv_gic_config_create();
            check(hv_gic_config_set_distributor_base(cfg, dist_base), "hv_gic_config_set_distributor_base")?;
            check(hv_gic_config_set_redistributor_base(cfg, redist_base), "hv_gic_config_set_redistributor_base")?;
            let (msi_base, first, count) = messages;
            check(hv_gic_config_set_msi_region_base(cfg, msi_base), "hv_gic_config_set_msi_region_base")?;
            check(hv_gic_config_set_msi_interrupt_range(cfg, first, count), "hv_gic_config_set_msi_interrupt_range")?;
            check(hv_gic_create(cfg), "hv_gic_create")?;
            let (mut d, mut r) = (0usize, 0usize);
            check(hv_gic_get_distributor_size(&mut d), "hv_gic_get_distributor_size")?;
            check(hv_gic_get_redistributor_size(&mut r), "hv_gic_get_redistributor_size")?;
            Ok(Gic { dist_size: d, redist_size: r })
        }
    }

    /// Drive a shared peripheral interrupt line (`intid` is the GIC INTID, i.e. 32 + SPI number).
    pub fn set_spi(intid: u32, level: bool) {
        unsafe { hv_gic_set_spi(intid, level) };
    }

    /// Deliver a device's message: the write of `intid` to `address` in the message frame.
    pub fn send_msi(address: u64, intid: u32) {
        // An address outside the frame or a number outside its range is the guest's mistake, and does nothing.
        unsafe { hv_gic_send_msi(address, intid) };
    }
}
