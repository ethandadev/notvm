//! Which timer interrupts reach code that runs at EL2 (nested virtualization, M3 and newer), measured on this Mac: for
//! each of the three timers a machine has, and for each way HCR_EL2 can send interrupts to EL2. UEFI firmware runs
//! there without VHE, so which of these work decides whether it can boot with `--nested`.
//!
//! On an M3 Max with macOS 26: the virtual timer never fires at EL2, and the other two arrive with HCR_EL2.IMO but not
//! with TGE alone, which the architecture says is enough. firmware/ does without both.
//!
//! It needs the hypervisor entitlement, so build it, sign it, then run it:
//!
//! ```sh
//! cargo build --release --example el2_timers -p notvm-hv
//! codesign --force --sign - --entitlements entitlements.plist target/release/examples/el2_timers
//! target/release/examples/el2_timers
//! ```
use notvm_hv::ffi::*;
use notvm_hv::{el2_supported, Gic, Vcpu, Vm};

const BASE: u64 = 0x4000_0000;
const SIZE: usize = 64 << 10;
const DIST: u64 = 0x2_0000_0000;
const REDIST: u64 = 0x2_0010_0000;
const MESSAGES: u64 = 0x2_0400_0000;

const IMO: u64 = 1 << 4;
const TGE: u64 = 1 << 27;

// x0: HCR_EL2. x1: the timer (0 virtual, 1 physical, 2 the hypervisor's). x2: its interrupt. x3, x4: the distributor and the
// redistributor. It ends in an SMC with x0 = 1 from the interrupt's vector, or 0 when none came.
std::arch::global_asm!(
    ".p2align 11",
    ".globl _el2_program",
    "_el2_program:", // also the vector table: the entry is its first, unused, slot
    "b 2f",
    ".org _el2_program + 0x280", // IRQ from this level, on its own stack pointer
    "mrs x11, S3_0_C12_C12_0",   // ICC_IAR1_EL1
    "mov x0, #1",
    "b 5f",
    ".org _el2_program + 0x800",
    "2: adr x9, _el2_program",
    "msr vbar_el2, x9",
    "msr hcr_el2, x0",
    "isb",
    "mrs x13, hcr_el2",
    "mov x9, #0xf",
    "msr S3_4_C12_C9_5, x9", // ICC_SRE_EL2
    "isb",
    "mov w9, #0x12", // affinity routing, group 1
    "str w9, [x3]",
    "ldr w9, [x4, #0x14]", // GICR_WAKER: awake
    "bic w9, w9, #2",
    "str w9, [x4, #0x14]",
    "add x5, x4, #0x10, lsl #12",
    "mov w9, #-1",
    "str w9, [x5, #0x80]", // all in group 1
    "mov w9, #1",
    "lsl w9, w9, w2",
    "str w9, [x5, #0x100]",
    "mov x9, #0xff",
    "msr S3_0_C4_C6_0, x9", // ICC_PMR_EL1
    "mov x9, #1",
    "msr S3_0_C12_C12_7, x9", // ICC_IGRPEN1_EL1
    "isb",
    "mov x9, #24000", // a millisecond
    "mov x8, #1",
    "cmp x1, #1",
    "b.eq 3f",
    "b.gt 4f",
    "msr cntv_tval_el0, x9",
    "msr cntv_ctl_el0, x8",
    "b 6f",
    "3: msr cntp_tval_el0, x9",
    "msr cntp_ctl_el0, x8",
    "b 6f",
    "4: msr cnthp_tval_el2, x9",
    "msr cnthp_ctl_el2, x8",
    "6: isb",
    "msr daifclr, #2",
    "mrs x10, cntvct_el0",
    "add x10, x10, #2400, lsl #12", // some 400 ms
    "7: mrs x9, cntvct_el0",
    "cmp x9, x10",
    "b.lo 7b",
    "msr daifset, #2",
    "mov x0, #0",
    "5: mrs x12, isr_el1",
    "ldr w14, [x5, #0x200]",   // GICR_ISPENDR0
    "mrs x15, S3_0_C12_C12_2", // ICC_HPPIR1_EL1
    "cmp x1, #1",
    "b.eq 8f",
    "b.gt 9f",
    "mrs x16, cntv_ctl_el0",
    "smc #0",
    "8: mrs x16, cntp_ctl_el0",
    "smc #0",
    "9: mrs x16, cnthp_ctl_el2",
    "smc #0",
    ".globl _el2_program_end",
    "_el2_program_end:",
);

extern "C" {
    static el2_program: u8;
    static el2_program_end: u8;
    fn sys_icache_invalidate(start: *mut libc::c_void, len: usize);
}

fn main() {
    if !el2_supported().unwrap_or(false) {
        eprintln!("this Mac does not give a machine EL2 (an M3 or newer and macOS 15 are needed)");
        std::process::exit(1);
    }
    let mut arguments = std::env::args().skip(1);
    if let (Some(hcr), Some(timer)) = (arguments.next(), arguments.next()) {
        return one(hcr.parse().unwrap(), timer.parse().unwrap());
    }
    // One machine for each, since a process has only one: nothing is left over from the try before.
    let me = std::env::current_exe().unwrap();
    for (name, hcr) in [("nothing", 0), ("IMO", IMO), ("TGE", TGE), ("TGE and IMO", TGE | IMO)] {
        println!("HCR_EL2 with {name}:");
        for timer in 0..3 {
            std::process::Command::new(&me).args([hcr.to_string(), timer.to_string()]).status().unwrap();
        }
    }
}

fn one(hcr: u64, timer: u64) {
    let vm = Vm::configured(false, true).expect("a machine with EL2");
    let _gic = Gic::new(DIST, REDIST, (MESSAGES, 128, 64)).expect("an interrupt controller");
    // SAFETY: fresh memory of the machine's own, which holds the program, both ends of which are in this file.
    unsafe {
        let memory = libc::mmap(
            std::ptr::null_mut(),
            SIZE,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_ANON | libc::MAP_PRIVATE,
            -1,
            0,
        );
        assert_ne!(memory, libc::MAP_FAILED);
        let (from, to) = (&raw const el2_program, &raw const el2_program_end);
        std::ptr::copy_nonoverlapping(from, memory.cast::<u8>(), to.offset_from(from) as usize);
        sys_icache_invalidate(memory, SIZE);
        vm.map(memory.cast(), BASE, SIZE, HV_MEMORY_READ | HV_MEMORY_WRITE | HV_MEMORY_EXEC).unwrap();
    }
    let vcpu = Vcpu::new().unwrap();
    vcpu.set_sys_reg(HV_SYS_REG_MPIDR_EL1, 1 << 31).unwrap();
    let (name, interrupt) = [("virtual", 27), ("physical", 30), ("hypervisor's", 26)][timer as usize];
    for (n, value) in [hcr, timer, interrupt, DIST, REDIST].into_iter().enumerate() {
        vcpu.set_reg(HV_REG_X0 + n as u32, value).unwrap();
    }
    vcpu.set_reg(HV_REG_PC, BASE).unwrap();
    vcpu.set_reg(HV_REG_CPSR, 0x3c9).unwrap(); // EL2h, interrupts masked, MMU off
    let mut trapped = String::new();
    loop {
        let exit = vcpu.run().expect("hv_vcpu_run");
        let syndrome = exit.exception.syndrome;
        match (exit.reason, syndrome >> 26) {
            (HV_EXIT_REASON_EXCEPTION, 0x17) => break,
            (HV_EXIT_REASON_EXCEPTION, 0x18) => {
                trapped += &format!(" {syndrome:#x}");
                let pc = vcpu.get_reg(HV_REG_PC).unwrap();
                vcpu.set_reg(HV_REG_PC, pc + 4).unwrap();
            }
            (HV_EXIT_REASON_VTIMER_ACTIVATED, _) => trapped += " vtimer",
            (reason, class) => {
                println!("  {name}: exit {reason}, class {class:#x}, syndrome {syndrome:#x}");
                return;
            }
        }
    }
    let x = |n| vcpu.get_reg(HV_REG_X0 + n).unwrap();
    println!(
        "  the {name} timer ({interrupt}): {} | timer control {:#x}, pending {:#x}, highest {}, ISR_EL1 {:#x}, HCR_EL2 {:#x}{}",
        if x(0) == 1 { format!("interrupt {} taken", x(11)) } else { "NO interrupt".into() },
        x(16), x(14), x(15), x(12), x(13),
        if trapped.is_empty() { String::new() } else { format!(", exits{trapped}") }
    );
}
