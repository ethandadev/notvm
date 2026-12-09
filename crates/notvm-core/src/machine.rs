//! vCPU threads, exit handling and PSCI.
use crate::bus::Bus;
use notvm_hv::ffi::*;
use notvm_hv::Vcpu;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

const PSCI_VERSION: u64 = 0x8400_0000;
const PSCI_CPU_OFF: u64 = 0x8400_0002;
const PSCI_CPU_ON_32: u64 = 0x8400_0003;
const PSCI_CPU_ON_64: u64 = 0xc400_0003;
const PSCI_AFFINITY_INFO_64: u64 = 0xc400_0004;
const PSCI_MIGRATE_INFO_TYPE: u64 = 0x8400_0006;
const PSCI_SYSTEM_OFF: u64 = 0x8400_0008;
const PSCI_SYSTEM_RESET: u64 = 0x8400_0009;
const PSCI_FEATURES: u64 = 0x8400_000a;

const PSCI_SUCCESS: u64 = 0;
const PSCI_NOT_SUPPORTED: u64 = -1i64 as u64;
const PSCI_INVALID_PARAMS: u64 = -2i64 as u64;
const PSCI_ALREADY_ON: u64 = -4i64 as u64;

type CpuStarter = Option<Sender<(u64, u64)>>;

pub struct Machine {
    pub bus: Bus,
    starters: Mutex<Vec<CpuStarter>>,
    on_exit: Box<dyn Fn() + Send + Sync>,
}

impl Machine {
    pub fn new(bus: Bus, on_exit: Box<dyn Fn() + Send + Sync>) -> Machine {
        Machine { bus, starters: Mutex::new(Vec::new()), on_exit }
    }

    /// Create all vCPU threads (in order, so GIC redistributors line up) and boot CPU 0.
    pub fn run(self: Arc<Self>, ncpus: u32, entry: u64, x0: u64) {
        let mut handles = Vec::new();
        for idx in 0..ncpus {
            let (tx, rx) = channel::<(u64, u64)>();
            let (ready_tx, ready_rx) = channel::<()>();
            self.starters.lock().unwrap().push(Some(tx));
            let m = self.clone();
            handles.push(std::thread::spawn(move || m.vcpu_thread(idx, rx, ready_tx)));
            ready_rx.recv().expect("vcpu failed to initialise");
        }
        // Start the boot CPU.
        self.cpu_on(0, entry, x0);
        for h in handles {
            let _ = h.join();
        }
    }

    fn cpu_on(&self, idx: usize, pc: u64, ctx: u64) -> u64 {
        let mut s = self.starters.lock().unwrap();
        match s.get_mut(idx) {
            None => PSCI_INVALID_PARAMS,
            Some(slot) => match slot.take() {
                Some(tx) => {
                    let _ = tx.send((pc, ctx));
                    PSCI_SUCCESS
                }
                None => PSCI_ALREADY_ON,
            },
        }
    }

    fn vcpu_thread(self: Arc<Self>, idx: u32, start: Receiver<(u64, u64)>, ready: Sender<()>) {
        let vcpu = Vcpu::new().expect("hv_vcpu_create");
        vcpu.set_sys_reg(HV_SYS_REG_MPIDR_EL1, idx as u64).expect("set MPIDR");
        ready.send(()).unwrap();
        let (pc, ctx) = match start.recv() {
            Ok(v) => v,
            Err(_) => return,
        };
        vcpu.set_reg(HV_REG_PC, pc).unwrap();
        vcpu.set_reg(HV_REG_X0, ctx).unwrap();
        vcpu.set_reg(HV_REG_CPSR, 0x3c5).unwrap(); // EL1h, DAIF masked
        self.run_loop(&vcpu, idx);
    }

    fn run_loop(&self, vcpu: &Vcpu, idx: u32) {
        loop {
            crate::timing::mark_first_run();
            let exit = vcpu.run().expect("hv_vcpu_run");
            match exit.reason {
                HV_EXIT_REASON_EXCEPTION => {}
                HV_EXIT_REASON_VTIMER_ACTIVATED | HV_EXIT_REASON_CANCELED => continue,
                r => panic!("cpu{idx}: unexpected exit reason {r}"),
            }
            let esr = exit.exception.syndrome;
            match esr >> 26 {
                0x01 => {
                    // WFI/WFE: skip it; the guest re-checks for work.
                    self.advance_pc(vcpu);
                    std::thread::yield_now();
                }
                0x16 => {
                    if self.psci(vcpu, idx) {
                        return;
                    }
                }
                0x17 => {
                    // SMC: not implemented; report NOT_SUPPORTED.
                    vcpu.set_reg(HV_REG_X0, PSCI_NOT_SUPPORTED).unwrap();
                    self.advance_pc(vcpu);
                }
                0x18 => {
                    // Trapped system register access: treat as RAZ/WI.
                    if esr & 1 == 1 {
                        let rt = ((esr >> 5) & 0x1f) as u32;
                        if rt != 31 {
                            vcpu.set_reg(HV_REG_X0 + rt, 0).unwrap();
                        }
                    }
                    self.advance_pc(vcpu);
                }
                0x24 => self.mmio(vcpu, idx, &exit.exception),
                ec => {
                    let pc = vcpu.get_reg(HV_REG_PC).unwrap_or(0);
                    eprintln!(
                        "cpu{idx}: unhandled exception class 0x{ec:x} esr=0x{esr:x} pc=0x{pc:x} far=0x{:x}",
                        exit.exception.virtual_address
                    );
                    (self.on_exit)();
                    std::process::exit(1);
                }
            }
        }
    }

    fn advance_pc(&self, vcpu: &Vcpu) {
        let pc = vcpu.get_reg(HV_REG_PC).unwrap();
        vcpu.set_reg(HV_REG_PC, pc + 4).unwrap();
    }

    fn mmio(&self, vcpu: &Vcpu, idx: u32, e: &hv_vcpu_exit_exception_t) {
        let esr = e.syndrome;
        let isv = esr & (1 << 24) != 0;
        let write = esr & (1 << 6) != 0;
        let size = 1usize << ((esr >> 22) & 3);
        let srt = ((esr >> 16) & 0x1f) as u32;
        let addr = e.physical_address;
        if !isv {
            let pc = vcpu.get_reg(HV_REG_PC).unwrap_or(0);
            eprintln!("cpu{idx}: MMIO abort without syndrome at 0x{addr:x} pc=0x{pc:x}");
            (self.on_exit)();
            std::process::exit(1);
        }
        let mask = if size == 8 { u64::MAX } else { (1u64 << (size * 8)) - 1 };
        if write {
            let v = if srt == 31 { 0 } else { vcpu.get_reg(HV_REG_X0 + srt).unwrap() } & mask;
            if !self.bus.write(addr, size, v) {
                eprintln!("cpu{idx}: write to unmapped 0x{addr:x} = 0x{v:x}");
            }
        } else {
            let v = self.bus.read(addr, size).unwrap_or_else(|| {
                eprintln!("cpu{idx}: read from unmapped 0x{addr:x}");
                0
            }) & mask;
            if srt != 31 {
                vcpu.set_reg(HV_REG_X0 + srt, v).unwrap();
            }
        }
        self.advance_pc(vcpu);
    }

    /// Handle an HVC call. Returns true if this vCPU should stop running.
    fn psci(&self, vcpu: &Vcpu, _idx: u32) -> bool {
        let get = |n: u32| vcpu.get_reg(HV_REG_X0 + n).unwrap();
        let func = get(0) & 0xffff_ffff;
        let ret = match func {
            PSCI_VERSION => 0x0001_0000, // 1.0
            PSCI_CPU_ON_32 | PSCI_CPU_ON_64 => self.cpu_on((get(1) & 0xff) as usize, get(2), get(3)),
            PSCI_AFFINITY_INFO_64 => 0, // report ON; the guest only polls this on teardown paths
            PSCI_MIGRATE_INFO_TYPE => 2, // no migration needed
            PSCI_FEATURES => match get(1) & 0xffff_ffff {
                PSCI_VERSION | PSCI_CPU_ON_32 | PSCI_CPU_ON_64 | PSCI_SYSTEM_OFF | PSCI_SYSTEM_RESET | PSCI_CPU_OFF => {
                    0
                }
                _ => PSCI_NOT_SUPPORTED,
            },
            PSCI_CPU_OFF => return true,
            PSCI_SYSTEM_OFF | PSCI_SYSTEM_RESET => {
                (self.on_exit)();
                std::process::exit(0);
            }
            _ => PSCI_NOT_SUPPORTED,
        };
        vcpu.set_reg(HV_REG_X0, ret).unwrap();
        false
    }
}
