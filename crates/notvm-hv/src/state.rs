//! What a processor and the interrupt controller hold, taken out and put back.

use crate::ffi::*;
use crate::{check, HvError, Vcpu};
use std::arch::asm;
use std::ffi::c_void;

/// X0 to X30, PC, FPCR, FPSR and CPSR, which `hv_reg_t` numbers from 0.
pub const REGISTERS: usize = 35;
pub const VECTORS: usize = 32;

/// The system registers a running system can have changed: translation, exception handling, the pointer
/// authentication keys, thread pointers, debug control and the virtual timer. The identification registers are set up
/// when a processor is created and are not among them. CNTV_CVAL comes before CNTV_CTL, which arms it. The guest's
/// breakpoint and watchpoint registers follow in the saved list, those that hold anything: how many there are is the
/// processor's to say.
const SYSTEM: [u16; 35] = [
    0x8010, 0x8012, // MDCCINT, MDSCR
    0xc080, 0xc082, // SCTLR, CPACR
    0xc100, 0xc101, 0xc102, // TTBR0, TTBR1, TCR
    0xc108, 0xc109, 0xc10a, 0xc10b, 0xc110, 0xc111, 0xc112, 0xc113, 0xc118, 0xc119, // pointer authentication keys
    0xc200, 0xc201, 0xc208, // SPSR, ELR, SP_EL0
    0xc288, 0xc289, 0xc290, 0xc300, 0xc3a0, // AFSR0, AFSR1, ESR, FAR, PAR
    0xc510, 0xc518, // MAIR, AMAIR
    0xc600, 0xc681, 0xc684, 0xc708, // VBAR, CONTEXTIDR, TPIDR_EL1, CNTKCTL
    0xd000, 0xde82, // CSSELR, TPIDR_EL0
    0xde83, 0xe208, // TPIDRRO, SP_EL1
];
/// CNTV_CVAL_EL0 and CNTV_CTL_EL0.
const TIMER: [u16; 2] = [0xdf1a, HV_SYS_REG_CNTV_CTL_EL0];

/// The interrupt controller's registers that are part of each processor: SRE and CTLR, which say how the others are
/// read, then the priority mask, the binary points, the active priorities and the group enables.
const INTERRUPT: [u16; 9] = [0xc665, 0xc664, 0xc230, 0xc643, 0xc663, 0xc644, 0xc648, 0xc666, 0xc667];

extern "C" {
    fn hv_vcpu_get_simd_fp_reg(vcpu: hv_vcpu_t, reg: u32, value: *mut [u8; 16]) -> hv_return_t;
    fn hv_vcpu_set_simd_fp_reg(); // takes its value in a vector register: see `set_vector`
    fn hv_vcpu_get_vtimer_mask(vcpu: hv_vcpu_t, masked: *mut bool) -> hv_return_t;
    fn hv_vcpu_set_vtimer_mask(vcpu: hv_vcpu_t, masked: bool) -> hv_return_t;
    fn hv_gic_get_icc_reg(vcpu: hv_vcpu_t, reg: u16, value: *mut u64) -> hv_return_t;
    fn hv_gic_set_icc_reg(vcpu: hv_vcpu_t, reg: u16, value: u64) -> hv_return_t;
    fn hv_gic_state_create() -> *mut c_void;
    fn hv_gic_state_get_size(state: *mut c_void, size: *mut usize) -> hv_return_t;
    fn hv_gic_state_get_data(state: *mut c_void, data: *mut u8) -> hv_return_t;
    fn hv_gic_set_state(data: *const u8, size: usize) -> hv_return_t;
    fn os_release(object: *mut c_void);
}

/// How many pairs of breakpoint registers and of watchpoint registers ID_AA64DFR0_EL1 says there are.
pub fn debug_counts(dfr0: u64) -> (usize, usize) {
    let field = |at: u64| ((dfr0 >> at) & 0xf) as usize + 1;
    (field(12), field(20))
}

/// The value and control register of every breakpoint and watchpoint the processor has.
fn debug_pairs(vcpu: &Vcpu) -> Result<impl Iterator<Item = (u16, u16)>, HvError> {
    let (breakpoints, watchpoints) = debug_counts(vcpu.get_sys_reg(HV_SYS_REG_ID_AA64DFR0_EL1)?);
    let of = |value: u16, control: u16, count: usize| (0..count as u16).map(move |n| (value + 8 * n, control + 8 * n));
    Ok(of(HV_SYS_REG_DBGBVR0_EL1, HV_SYS_REG_DBGBCR0_EL1, breakpoints).chain(of(
        HV_SYS_REG_DBGWVR0_EL1,
        HV_SYS_REG_DBGWCR0_EL1,
        watchpoints,
    )))
}

/// Make the debug state that of a processor just switched on: nothing set, and the guest's accesses to the debug
/// registers its own again. It must be the calling thread's, and not running.
pub fn reset_debug(vcpu: &Vcpu) -> Result<(), HvError> {
    vcpu.set_trap_debug_reg_accesses(false)?;
    vcpu.set_sys_reg(HV_SYS_REG_MDSCR_EL1, 0)?;
    for (value, control) in debug_pairs(vcpu)? {
        vcpu.set_sys_reg(control, 0)?;
        vcpu.set_sys_reg(value, 0)?;
    }
    Ok(())
}

/// A vector register, V0 to V31.
pub fn vector(vcpu: &Vcpu, reg: u32) -> Result<[u8; 16], HvError> {
    let mut value = [0; 16];
    // SAFETY: a vector register is 16 bytes, and `value` is that large.
    check(unsafe { hv_vcpu_get_simd_fp_reg(vcpu.id(), reg, &mut value) }, "hv_vcpu_get_simd_fp_reg")?;
    Ok(value)
}

/// `hv_vcpu_set_simd_fp_reg`, which takes the value itself in `q0`. Rust cannot yet pass a vector to C, so the call is
/// made by hand.
pub fn set_vector(vcpu: &Vcpu, reg: u32, value: &[u8; 16]) -> Result<(), HvError> {
    let result: u64;
    // SAFETY: the arguments go where the C calling convention puts them (x0, x1, q0), everything a C function may
    // change is declared changed, and `value` is 16 readable bytes.
    unsafe {
        asm!(
            "ldr q0, [x2]",
            "bl {function}",
            function = sym hv_vcpu_set_simd_fp_reg,
            inout("x0") vcpu.id() => result,
            inout("x1") u64::from(reg) => _,
            inout("x2") value.as_ptr() => _,
            clobber_abi("C"),
        );
    }
    check(result as hv_return_t, "hv_vcpu_set_simd_fp_reg")
}

/// Everything one processor holds. Registers are kept with their numbers, so that a saved list can be checked against
/// what this build knows.
#[derive(Clone, Debug, PartialEq)]
pub struct CpuState {
    pub registers: [u64; REGISTERS],
    pub vectors: [[u8; 16]; VECTORS],
    /// (system register, value).
    pub system: Vec<(u16, u64)>,
    /// (interrupt controller register, value).
    pub interrupt: Vec<(u16, u64)>,
    pub timer_masked: bool,
}

impl CpuState {
    /// Read a processor. It must be the calling thread's, and not running.
    pub fn read(vcpu: &Vcpu) -> Result<CpuState, HvError> {
        let mut registers = [0; REGISTERS];
        for (i, value) in registers.iter_mut().enumerate() {
            *value = vcpu.get_reg(i as u32)?;
        }
        let mut vectors = [[0; 16]; VECTORS];
        for (i, value) in vectors.iter_mut().enumerate() {
            *value = vector(vcpu, i as u32)?;
        }
        let system = SYSTEM.iter().chain(&TIMER).map(|&r| Ok((r, vcpu.get_sys_reg(r)?)));
        let mut debug = Vec::new();
        for (value, control) in debug_pairs(vcpu)? {
            let held = [(value, vcpu.get_sys_reg(value)?), (control, vcpu.get_sys_reg(control)?)];
            if held.iter().any(|&(_, v)| v != 0) {
                debug.extend(held);
            }
        }
        let interrupt = INTERRUPT.iter().map(|&r| {
            let mut value = 0;
            // SAFETY: the calling thread's processor.
            check(unsafe { hv_gic_get_icc_reg(vcpu.id(), r, &mut value) }, "hv_gic_get_icc_reg")?;
            Ok((r, value))
        });
        let mut timer_masked = false;
        // SAFETY: as above.
        check(unsafe { hv_vcpu_get_vtimer_mask(vcpu.id(), &mut timer_masked) }, "hv_vcpu_get_vtimer_mask")?;
        Ok(CpuState {
            registers,
            vectors,
            system: system.chain(debug.into_iter().map(Ok)).collect::<Result<_, HvError>>()?,
            interrupt: interrupt.collect::<Result<_, HvError>>()?,
            timer_masked,
        })
    }

    /// Put it all into a processor of the calling thread that has not run yet. The interrupt controller's own state
    /// has to be in place first.
    pub fn write(&self, vcpu: &Vcpu) -> Result<(), HvError> {
        for (i, &value) in self.registers.iter().enumerate() {
            vcpu.set_reg(i as u32, value)?;
        }
        for (i, value) in self.vectors.iter().enumerate() {
            set_vector(vcpu, i as u32, value)?;
        }
        for &(r, value) in &self.system {
            vcpu.set_sys_reg(r, value)?;
        }
        for &(r, value) in &self.interrupt {
            // SAFETY: as above.
            check(unsafe { hv_gic_set_icc_reg(vcpu.id(), r, value) }, "hv_gic_set_icc_reg")?;
        }
        // SAFETY: as above.
        check(unsafe { hv_vcpu_set_vtimer_mask(vcpu.id(), self.timer_masked) }, "hv_vcpu_set_vtimer_mask")
    }
}

/// The interrupt controller's shared state, as the hypervisor packs it. Every processor must be stopped.
pub fn save_interrupts() -> Result<Vec<u8>, HvError> {
    // SAFETY: the object is ours until released, and the buffer is the size it asks for.
    unsafe {
        let state = hv_gic_state_create();
        if state.is_null() {
            return Err(HvError(-1, "hv_gic_state_create"));
        }
        let mut size = 0;
        let data = check(hv_gic_state_get_size(state, &mut size), "hv_gic_state_get_size").and_then(|()| {
            let mut data = vec![0; size];
            check(hv_gic_state_get_data(state, data.as_mut_ptr()), "hv_gic_state_get_data")?;
            Ok(data)
        });
        os_release(state);
        data
    }
}

/// Put it back, after every processor has been created and before any has run. A newer macOS may refuse what an older
/// one saved.
pub fn restore_interrupts(data: &[u8]) -> Result<(), HvError> {
    // SAFETY: the hypervisor reads the buffer and checks what is in it.
    check(unsafe { hv_gic_set_state(data.as_ptr(), data.len()) }, "hv_gic_set_state")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Gic, Vm};

    /// Needs the hypervisor entitlement, so it is not run with the others:
    /// `cargo test -p notvm-hv --no-run`, then sign the test program with `entitlements.plist` and run it with
    /// `--ignored`.
    #[test]
    #[ignore]
    fn a_processor_and_the_interrupt_controller_come_back_as_they_were() {
        let _vm = Vm::new().unwrap();
        Gic::new(0x2_0000_0000, 0x2_0010_0000, (0x2_0400_0000, 128, 64)).unwrap();
        let vcpu = Vcpu::new().unwrap();
        let fresh = CpuState::read(&vcpu).unwrap();
        let mut marked = fresh.clone();
        for (i, r) in marked.registers.iter_mut().enumerate().take(32) {
            *r = 0x1000 + i as u64;
        }
        for (i, v) in marked.vectors.iter_mut().enumerate() {
            *v = std::array::from_fn(|j| (i * 16 + j) as u8);
        }
        for (r, value) in &mut marked.system {
            if [0xc684, 0xde82, 0xc600, 0xc201].contains(r) {
                *value = 0xffff_0000_1234_5000;
            }
        }
        for (r, value) in &mut marked.interrupt {
            match *r {
                0xc230 => *value = 0xf0, // the priority mask
                0xc667 => *value = 1,    // group 1 on
                _ => {}
            }
        }
        // A watchpoint of the guest's own, not enabled.
        marked.system.extend([(HV_SYS_REG_DBGWVR0_EL1, 0x1000), (HV_SYS_REG_DBGWCR0_EL1, 0xff << 5)]);
        marked.timer_masked = true;
        marked.write(&vcpu).unwrap();
        assert_eq!(CpuState::read(&vcpu).unwrap(), marked);

        let interrupts = save_interrupts().unwrap();
        assert!(!interrupts.is_empty());
        restore_interrupts(&interrupts).unwrap();
    }
}
