//! What a guest can time, measured on this Mac: the counter's frequency, whether a read of the physical counter leaves
//! the guest, whether it follows the virtual timer's offset, and what an exit costs. It makes a machine of one
//! processor and one page, with no disk and no firmware, and runs for a second or so.
//!
//! It needs the hypervisor entitlement, so build it, sign it, then run it:
//!
//! ```sh
//! cargo build --release --example timing_probe -p notvm-hv
//! codesign --force --sign - --entitlements entitlements.plist target/release/examples/timing_probe
//! target/release/examples/timing_probe
//! ```
use notvm_hv::ffi::*;
use notvm_hv::{Vcpu, Vm};

const BASE: u64 = 0x4000_0000;
/// Where nothing is mapped, as a device's registers are.
const DEVICE: u64 = 0x0900_0000;
const PAGE: usize = 16 << 10;
const EXITS: u64 = 100_000;
const READS: u64 = 1_000_000;

const HVC: u32 = 0xd400_0002;
const ISB: u32 = 0xd503_3fdf;
const BACK_ONE: u32 = 0x17ff_ffff; // b .-4
const LOAD_W0_X9: u32 = 0xb940_0120; // ldr w0, [x9]
const COUNT_DOWN: u32 = 0xf100_0484; // subs x4, x4, #1
const BACK_TWO_IF_NOT_ZERO: u32 = 0x54ff_ffc1; // b.ne .-8

// The counter registers' `op2`: CNTFRQ_EL0, CNTPCT_EL0, CNTVCT_EL0.
const CNTFRQ: u32 = 0;
const CNTPCT: u32 = 1;
const CNTVCT: u32 = 2;

/// `mrs x<rt>, <counter register>`.
fn mrs(op2: u32, rt: u32) -> u32 {
    0xd53b_e000 | (op2 << 5) | rt
}

extern "C" {
    fn mach_absolute_time() -> u64;
}

fn now() -> u64 {
    // SAFETY: always succeeds.
    unsafe { mach_absolute_time() }
}

struct Guest {
    vcpu: Vcpu,
    code: *mut u32,
}

impl Guest {
    fn load(&self, program: &[u32]) {
        // SAFETY: the programs are far shorter than the page.
        unsafe {
            std::ptr::copy_nonoverlapping(program.as_ptr(), self.code, program.len());
            sys_icache_invalidate(self.code.cast(), program.len() * 4);
        }
        self.vcpu.set_reg(HV_REG_PC, BASE).unwrap();
        self.vcpu.set_reg(HV_REG_CPSR, 0x3c5).unwrap(); // EL1h, interrupts masked, MMU off
    }

    /// The exception class and syndrome of the next exit.
    fn run(&self) -> (u64, u64) {
        let exit = self.vcpu.run().expect("hv_vcpu_run");
        assert_eq!(exit.reason, HV_EXIT_REASON_EXCEPTION, "an exit that is not an exception");
        (exit.exception.syndrome >> 26, exit.exception.syndrome)
    }

    fn skip(&self) {
        let pc = self.vcpu.get_reg(HV_REG_PC).unwrap();
        self.vcpu.set_reg(HV_REG_PC, pc + 4).unwrap();
    }

    fn x(&self, n: u32) -> u64 {
        self.vcpu.get_reg(HV_REG_X0 + n).unwrap()
    }

    /// The counters as the guest reads them, the host's counter at the same time, and whether CNTPCT_EL0 trapped.
    fn counters(&self) {
        self.load(&[mrs(CNTFRQ, 1), ISB, mrs(CNTVCT, 2), mrs(CNTPCT, 3), HVC]);
        let host = now();
        let mut trapped = false;
        loop {
            match self.run() {
                (0x18, _) => {
                    trapped = true;
                    self.skip();
                }
                (0x16, _) => break,
                (class, syndrome) => panic!("exit class {class:#x}, syndrome {syndrome:#x}"),
            }
        }
        println!("  host counter    {host}");
        println!("  CNTFRQ_EL0      {}", self.x(1));
        println!("  CNTVCT_EL0      {}", self.x(2));
        if trapped {
            println!("  CNTPCT_EL0      trapped");
        } else {
            println!("  CNTPCT_EL0      {} (not trapped)", self.x(3));
        }
    }

    /// Nanoseconds a turn of a loop that reads the counter `op2` takes, exits and all.
    fn read_cost(&self, op2: u32, frequency: u64) -> (f64, u64) {
        self.load(&[mrs(op2, 3), COUNT_DOWN, BACK_TWO_IF_NOT_ZERO, HVC]);
        self.vcpu.set_reg(HV_REG_X0 + 4, READS).unwrap();
        let (began, mut traps) = (now(), 0);
        loop {
            match self.run() {
                (0x18, _) => {
                    traps += 1;
                    self.skip();
                }
                (0x16, _) => break,
                (class, syndrome) => panic!("exit class {class:#x}, syndrome {syndrome:#x}"),
            }
        }
        (nanoseconds(now() - began, frequency) / READS as f64, traps)
    }

    /// Nanoseconds one exit of `class` takes, there and back, handled as notvm handles it but with no device behind.
    fn exit_cost(&self, program: &[u32], class: u64, frequency: u64) -> f64 {
        self.load(program);
        self.vcpu.set_reg(HV_REG_X0 + 9, DEVICE).unwrap();
        let began = now();
        for _ in 0..EXITS {
            let (got, syndrome) = self.run();
            assert_eq!(got, class, "syndrome {syndrome:#x}");
            if class == 0x24 {
                self.vcpu.set_reg(HV_REG_X0, 0).unwrap();
                self.skip();
            }
        }
        nanoseconds(now() - began, frequency) / EXITS as f64
    }
}

fn nanoseconds(ticks: u64, frequency: u64) -> f64 {
    ticks as f64 * 1e9 / frequency as f64
}

extern "C" {
    fn sys_icache_invalidate(start: *mut libc::c_void, len: usize);
}

fn main() {
    let vm = Vm::new().expect("hv_vm_create (is it signed with the hypervisor entitlement?)");
    // SAFETY: a fresh private mapping, kept until the process ends.
    let memory = unsafe {
        let p = libc::mmap(
            std::ptr::null_mut(),
            PAGE,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_ANON | libc::MAP_PRIVATE,
            -1,
            0,
        );
        assert_ne!(p, libc::MAP_FAILED);
        vm.map(p.cast(), BASE, PAGE, HV_MEMORY_READ | HV_MEMORY_WRITE | HV_MEMORY_EXEC).expect("map the page");
        p.cast::<u32>()
    };
    let guest = Guest { vcpu: Vcpu::new().expect("hv_vcpu_create"), code: memory };
    let frequency: u64;
    // SAFETY: CNTFRQ_EL0 is readable by any program.
    unsafe { std::arch::asm!("mrs {0}, cntfrq_el0", out(reg) frequency) };
    println!("host CNTFRQ_EL0 {frequency}");

    println!("with no timer offset, as a machine starts:");
    guest.vcpu.set_vtimer_offset(0).unwrap();
    guest.counters();
    println!("with the offset set to the host's counter, so that CNTVCT starts from zero:");
    guest.vcpu.set_vtimer_offset(now()).unwrap();
    guest.counters();

    let (virtual_ns, _) = guest.read_cost(CNTVCT, frequency);
    let (physical_ns, traps) = guest.read_cost(CNTPCT, frequency);
    println!("a read of CNTVCT_EL0  {virtual_ns:8.1} ns");
    println!("a read of CNTPCT_EL0  {physical_ns:8.1} ns ({traps} of {READS} trapped)");
    println!("an HVC and back       {:8.1} ns", guest.exit_cost(&[HVC, BACK_ONE], 0x16, frequency));
    println!("a device read         {:8.1} ns", guest.exit_cost(&[LOAD_W0_X9, BACK_ONE], 0x24, frequency));
}
