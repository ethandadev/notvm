//! vCPU threads, exit handling and PSCI.
use crate::bus::Bus;
use crate::cpus::Processors;
use crate::debug::Debugger;
use crate::emulate::{self, Translation};
use crate::mem::GuestRam;
use crate::pause::{self, Pause};
use crate::topology;
use notvm_hv::ffi::*;
use notvm_hv::ffi::{HV_SYS_REG_SCTLR_EL1, HV_SYS_REG_TCR_EL1, HV_SYS_REG_TTBR0_EL1, HV_SYS_REG_TTBR1_EL1};
use notvm_hv::ffi::{HV_SYS_REG_SCTLR_EL2, HV_SYS_REG_TCR_EL2, HV_SYS_REG_TTBR0_EL2, HV_SYS_REG_TTBR1_EL2};
use notvm_hv::state::CpuState;
use notvm_hv::Vcpu;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

const SMCCC_VERSION: u64 = 0x8000_0000;
const TRNG_VERSION: u64 = 0x8400_0050;
const TRNG_FEATURES: u64 = 0x8400_0051;
const TRNG_GET_UUID: u64 = 0x8400_0052;
const TRNG_RND32: u64 = 0x8400_0053;
const TRNG_RND64: u64 = 0xc400_0053;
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

/// Process exit status meaning "the guest asked for a reset".
pub const RESET_EXIT_CODE: i32 = 64;

/// The same from a process whose debug log is on, so that the next one has it on too.
pub const RESET_DEBUG_EXIT_CODE: i32 = 65;

/// Added to either of the two when the Mac's sound is muted, so that the next process stays silent.
pub const RESET_MUTED: i32 = 2;

/// The status for a process to end with when the machine is to be started again.
pub fn reset_exit_code() -> i32 {
    let code = if crate::log::enabled() { RESET_DEBUG_EXIT_CODE } else { RESET_EXIT_CODE };
    code + if crate::sound::muted() { RESET_MUTED } else { 0 }
}

/// How a processor's thread is told to begin.
enum Start {
    /// As PSCI's CPU_ON does: at an address, with one argument.
    On(u64, u64),
    /// Where a suspended machine left it.
    Carry(Box<CpuState>),
}

type CpuStarter = Option<Sender<Start>>;

/// How the machine begins.
pub enum Boot {
    /// Power on: the first processor starts at `entry` with `x0`. With `counter_from_zero` the guest's counter starts
    /// there too, as on a machine just switched on; without, it reads what the host's does.
    Fresh { entry: u64, x0: u64, counter_from_zero: bool },
    /// Carry on where a suspended machine stopped. The last thing before the guest runs again is to call `ready`,
    /// which gives the saved state up; if it fails, the machine does not start.
    Saved(Processors, Box<dyn FnOnce() -> Result<(), String> + Send>),
}

extern "C" {
    fn mach_absolute_time() -> u64;
}

pub struct Machine {
    pub bus: Bus,
    /// For reading the guest's page tables and instructions (see [`crate::emulate`]).
    ram: Arc<GuestRam>,
    /// VM exit counters by exception class (index 63 = non-exception exits).
    exits: Vec<AtomicU64>,
    trace_mmio: bool,
    /// The processors have the hypervisor's exception level (`--nested`), and begin in it.
    nested: bool,
    /// What `MIDR_EL1` reads in the guest: an Apple core's unless a laptop profile says otherwise (see `midr`).
    midr: u64,
    watchdog: std::sync::atomic::AtomicBool,
    starters: Mutex<Vec<CpuStarter>>,
    on_exit: Box<dyn Fn() + Send + Sync>,
    pause: Pause,
    /// The processors, to be made to exit when they are to be held.
    vcpus: Mutex<Vec<hv_vcpu_t>>,
    /// Set while the machine is being suspended: held processors are to hand in what they hold.
    capture: std::sync::atomic::AtomicBool,
    captured: Mutex<Vec<Option<CpuState>>>,
    /// From the moment a suspend begins until it is given up: the machine must not be set going under it.
    suspending: std::sync::atomic::AtomicBool,
    /// Whether it was already held when the suspend began, and so has to stay held if the suspend is given up.
    paused_before: std::sync::atomic::AtomicBool,
    /// Only with `--gdb`.
    debugger: std::sync::OnceLock<Arc<Debugger>>,
    /// Taken to make the pause's hold for the debugger agree with whether the debugger has them halted.
    debug_hold: Mutex<()>,
}

impl Machine {
    /// Before the process is ended from here.
    fn end(&self) {
        self.bus.power_down();
        (self.on_exit)();
    }

    /// What the machine takes of the Mac's memory (see [`crate::footprint`]).
    pub fn taken(&self) -> Option<crate::footprint::Taken> {
        crate::footprint::taken(&self.ram)
    }

    pub fn new(bus: Bus, ram: Arc<GuestRam>, on_exit: Box<dyn Fn() + Send + Sync>) -> Machine {
        Machine {
            watchdog: std::sync::atomic::AtomicBool::new(false),
            trace_mmio: std::env::var("NOTVM_TRACE_MMIO").is_ok(),
            nested: false,
            midr: crate::laptops::APPLE_MIDR,
            bus,
            ram,
            exits: (0..64).map(|_| AtomicU64::new(0)).collect(),
            starters: Mutex::new(Vec::new()),
            on_exit,
            pause: Pause::default(),
            vcpus: Mutex::new(Vec::new()),
            capture: Default::default(),
            captured: Mutex::new(Vec::new()),
            suspending: Default::default(),
            paused_before: Default::default(),
            debugger: Default::default(),
            debug_hold: Mutex::new(()),
        }
    }

    /// Start every processor at the hypervisor's level (EL2), as firmware hands over on a real machine, so that the
    /// guest can run machines of its own. The machine must have been made with it (`Vm::configured`). Before it runs.
    pub fn nested(mut self) -> Machine {
        self.nested = true;
        self
    }

    /// Have `MIDR_EL1` read `midr` in the guest rather than an Apple core's. Nothing else a processor reports
    /// changes: the feature registers, cache registers and counter stay the Mac's. Before the machine runs.
    pub fn midr(mut self, midr: u64) -> Machine {
        self.midr = midr;
        self
    }

    /// Let a debugger stop the processors and look into them. Before the machine runs.
    pub fn attach_debugger(&self, debugger: Arc<Debugger>) {
        if debugger.is_halted() {
            // SAFETY: always succeeds.
            self.pause.hold_for(unsafe { mach_absolute_time() }, pause::DEBUGGER);
        }
        let _ = self.debugger.set(debugger);
    }

    /// Stop every processor for the debugger. They are held once [`Debugger::wait_parked`] says so.
    pub fn debug_stop(&self) {
        if let Some(debugger) = self.debugger.get() {
            debugger.halt();
            self.hold_for_debugger();
        }
    }

    /// Set the processors going again after [`Machine::debug_stop`]: all of them, or with `step` only that one, for
    /// one instruction.
    pub fn debug_go(&self, step: Option<usize>) {
        if let Some(debugger) = self.debugger.get() {
            let _order = self.debug_hold.lock().unwrap();
            debugger.resume(step);
            // SAFETY: always succeeds.
            self.pause.release_for(unsafe { mach_absolute_time() }, pause::DEBUGGER);
        }
    }

    /// The guest's time stands still while the debugger has it stopped, as it does while paused. A processor calls
    /// this after it has halted them for the debugger, and the debugger may have let them go again in between: the
    /// hold is taken only if they are still halted, or nothing would ever let go of it.
    fn hold_for_debugger(&self) {
        {
            let _order = self.debug_hold.lock().unwrap();
            if !self.debugger.get().is_some_and(|d| d.is_halted()) {
                return;
            }
            // SAFETY: always succeeds.
            self.pause.hold_for(unsafe { mach_absolute_time() }, pause::DEBUGGER);
        }
        for &id in self.vcpus.lock().unwrap().iter() {
            Vcpu::request_exit(id);
        }
    }

    /// Hold every processor still. Devices keep answering the host, and the screen keeps its picture.
    pub fn pause(&self) {
        if !self.pause.is_held_by(pause::USER) {
            crate::debug!("machine", "paused");
        }
        // SAFETY: always succeeds.
        self.pause.hold(unsafe { mach_absolute_time() });
        for &id in self.vcpus.lock().unwrap().iter() {
            Vcpu::request_exit(id);
        }
    }

    pub fn resume(&self) {
        if self.suspending.load(Ordering::Acquire) {
            return;
        }
        if self.pause.is_held_by(pause::USER) {
            crate::debug!("machine", "resumed");
        }
        // SAFETY: always succeeds.
        self.pause.release(unsafe { mach_absolute_time() });
    }

    pub fn paused(&self) -> bool {
        self.pause.is_held()
    }

    /// Hold the machine and take what its processors and interrupt controller hold. It stays held: the caller saves
    /// the rest and ends the process, or calls [`Machine::abandon_suspend`] to carry on as before.
    /// `freeze` is called once the processors are held and before the interrupt controller is read: it has to stop
    /// whatever else raises interrupts, or one raised after the reading would be lost.
    pub fn suspend(&self, freeze: &dyn Fn()) -> Result<Processors, String> {
        if self.nested {
            // What the hypervisor's level holds, of the guest and of the machines inside it, is not saved.
            return Err("a machine started with --nested cannot be suspended: shut it down instead".into());
        }
        // Its breakpoints are in memory, and would be saved with it: none is attached, and none can attach until the
        // suspend is given up.
        if let Some(debugger) = self.debugger.get() {
            debugger.shut_out()?;
        }
        if self.suspending.swap(true, Ordering::AcqRel) {
            return Err("the machine is already being suspended".into());
        }
        self.paused_before.store(self.pause.is_held_by(pause::USER), Ordering::Release);
        let count = self.starters.lock().unwrap().len();
        *self.captured.lock().unwrap() = vec![None; count];
        self.capture.store(true, Ordering::Release);
        self.pause();
        let result = self.collect(freeze);
        self.capture.store(false, Ordering::Release);
        result
    }

    /// The suspend did not happen after all: carry on as before, which for a paused machine is staying paused.
    pub fn abandon_suspend(&self) {
        // A suspend refused before it began held nothing, so there is nothing to set going again.
        let held = self.suspending.swap(false, Ordering::AcqRel);
        if let Some(debugger) = self.debugger.get() {
            debugger.let_in();
        }
        if held && !self.paused_before.load(Ordering::Acquire) {
            self.resume();
        }
    }

    fn collect(&self, freeze: &dyn Fn()) -> Result<Processors, String> {
        for _ in 0..2000 {
            {
                // Both at once: a processor still running could switch another one on.
                let captured = self.captured.lock().unwrap();
                let starters = self.starters.lock().unwrap();
                if captured.iter().zip(starters.iter()).all(|(state, off)| state.is_some() || off.is_some()) {
                    let cpus = captured.clone();
                    drop((captured, starters));
                    freeze();
                    let interrupts = notvm_hv::state::save_interrupts().map_err(|e| e.to_string())?;
                    let counter = self.pause.counter().ok_or("the machine was resumed while it was being suspended")?;
                    return Ok(Processors { cpus, interrupts, counter });
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Err("a processor did not stop".into())
    }

    /// Create all vCPU threads (in order, so GIC redistributors line up) and boot CPU 0, or set them all going where
    /// they were. Returns when the last processor has stopped, or at once if a saved state is refused.
    pub fn run(self: Arc<Self>, ncpus: u32, boot: Boot) -> Result<(), String> {
        // Each processor's thread holds a sender until it ends. Waiting for them on a channel rather than joining
        // them matters: a thread being joined takes on the class of the one joining it, which would put a processor
        // meant for the efficiency cores back on the performance ones (see `cores`).
        let (running, stopped) = channel::<()>();
        for idx in 0..ncpus {
            let (tx, rx) = channel::<Start>();
            let (ready_tx, ready_rx) = channel::<()>();
            self.starters.lock().unwrap().push(Some(tx));
            let m = self.clone();
            let running = running.clone();
            std::thread::spawn(move || {
                m.vcpu_thread(idx, rx, ready_tx);
                drop(running);
            });
            ready_rx.recv().expect("vcpu failed to initialise");
        }
        drop(running);
        match boot {
            Boot::Fresh { entry, x0, counter_from_zero } => {
                if counter_from_zero {
                    // SAFETY: always succeeds.
                    self.pause.start_counter(unsafe { mach_absolute_time() });
                }
                self.cpu_on(0, entry, x0);
            }
            Boot::Saved(saved, ready) => {
                if saved.cpus.len() != ncpus as usize {
                    return Err("the machine was suspended with another number of processors".into());
                }
                // Every processor exists and none has run: the only time the interrupt controller can be put back.
                notvm_hv::state::restore_interrupts(&saved.interrupts)
                    .map_err(|e| format!("this macOS does not take the saved interrupt controller ({e})"))?;
                ready()?;
                // SAFETY: always succeeds.
                self.pause.set_counter(saved.counter, unsafe { mach_absolute_time() });
                let mut starters = self.starters.lock().unwrap();
                for (slot, cpu) in starters.iter_mut().zip(saved.cpus) {
                    if let Some(cpu) = cpu {
                        if let Some(tx) = slot.take() {
                            let _ = tx.send(Start::Carry(Box::new(cpu)));
                        }
                    }
                }
            }
        }
        // Ends when every thread has dropped its sender.
        while stopped.recv().is_ok() {}
        Ok(())
    }

    fn cpu_on(&self, idx: usize, pc: u64, ctx: u64) -> u64 {
        let mut s = self.starters.lock().unwrap();
        match s.get_mut(idx) {
            None => PSCI_INVALID_PARAMS,
            Some(slot) => match slot.take() {
                Some(tx) => {
                    let _ = tx.send(Start::On(pc, ctx));
                    PSCI_SUCCESS
                }
                None => PSCI_ALREADY_ON,
            },
        }
    }

    /// Print exit statistics (only with `--timings`).
    fn print_stats(&self) {
        if !crate::timing::enabled() {
            return;
        }
        let names =
            [(0x01, "WFI/WFE"), (0x16, "HVC (PSCI)"), (0x17, "SMC"), (0x18, "sysreg trap"), (0x24, "MMIO data abort")];
        eprintln!("[stats] VM exits:");
        for (ec, name) in names {
            eprintln!("[stats]   {name:<16} {}", self.exits[ec].load(Ordering::Relaxed));
        }
        eprintln!("[stats]   {:<16} {}", "other", self.exits[63].load(Ordering::Relaxed));
        eprintln!("[stats] device registers (address, accesses, ms waiting for the device, ms inside it):");
        for (base, accesses, waiting, inside) in self.bus.spent().into_iter().filter(|row| row.1 > 0) {
            let ms = |ns: u64| ns as f64 / 1e6;
            eprintln!("[stats]   {base:#12x} {accesses:>10} {:>10.1} {:>10.1}", ms(waiting), ms(inside));
        }
    }

    fn vcpu_thread(self: Arc<Self>, idx: u32, start: Receiver<Start>, ready: Sender<()>) {
        // On the cores asked for (see `cores`): by default the performance ones, unless the machine is to stay out of
        // the way of the Mac.
        let mut cores = crate::cores::Follow::new(crate::cores::Role::Processor);
        let vcpu = Vcpu::new().expect("hv_vcpu_create");
        crate::crash::running(vcpu.id());
        vcpu.set_sys_reg(HV_SYS_REG_MPIDR_EL1, topology::mpidr(idx)).expect("set MPIDR");
        // Present a real core's identity instead of part 0: by default an Apple one (implementer 0x61, part 0x039 =
        // M2 Max "Avalanche"), or the one of a laptop profile with `--midr profile`.
        let _ = vcpu.set_sys_reg(HV_SYS_REG_MIDR_EL1, self.midr);
        // Announce performance counters (ID_AA64DFR0_EL1.PMUVer = PMUv3), as every real core has them. The
        // hypervisor leaves the field at zero, which makes the counter registers undefined: Windows' boot loader
        // reads one without asking and stops there.
        let dfr0 = vcpu.get_sys_reg(HV_SYS_REG_ID_AA64DFR0_EL1).expect("read ID_AA64DFR0_EL1");
        vcpu.set_sys_reg(HV_SYS_REG_ID_AA64DFR0_EL1, (dfr0 & !0xf00) | 0x100).expect("set ID_AA64DFR0_EL1");
        self.vcpus.lock().unwrap().push(vcpu.id());
        ready.send(()).unwrap();
        // NOTVM_WATCHDOG=<secs>: debugging aid. Stops vCPU 0 after N seconds and dumps its registers.
        if idx == 0 {
            if let Some(secs) = std::env::var("NOTVM_WATCHDOG").ok().and_then(|v| v.parse::<u64>().ok()) {
                let id = vcpu.id();
                self.watchdog.store(true, Ordering::Relaxed);
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(secs));
                    Vcpu::request_exit(id);
                });
            }
        }
        // PSCI starts a core with the MMU and caches off: remember that state for a CPU_ON after CPU_OFF.
        let reset_sctlr = vcpu.get_sys_reg(HV_SYS_REG_SCTLR_EL1).expect("read SCTLR_EL1");
        let reset_el2 = self.nested.then(|| {
            [HV_SYS_REG_SCTLR_EL2, HV_SYS_REG_HCR_EL2]
                .map(|r| (r, vcpu.get_sys_reg(r).expect("read a register of EL2")))
        });
        let mut start = start;
        while let Ok(how) = start.recv() {
            match how {
                Start::On(pc, ctx) => {
                    vcpu.set_sys_reg(HV_SYS_REG_SCTLR_EL1, reset_sctlr).unwrap();
                    vcpu.set_sys_reg(HV_SYS_REG_CNTV_CTL_EL0, 0).unwrap();
                    notvm_hv::state::reset_debug(&vcpu).expect("reset the debug registers");
                    vcpu.set_reg(HV_REG_PC, pc).unwrap();
                    vcpu.set_reg(HV_REG_X0, ctx).unwrap();
                    if let Some(reset) = reset_el2 {
                        for (r, value) in reset {
                            vcpu.set_sys_reg(r, value).unwrap();
                        }
                        vcpu.set_sys_reg(HV_SYS_REG_CNTHP_CTL_EL2, 0).unwrap();
                    }
                    vcpu.set_reg(HV_REG_CPSR, start_cpsr(self.nested)).unwrap();
                }
                Start::Carry(state) => state.write(&vcpu).expect("put the processor back as it was"),
            }
            self.run_loop(&vcpu, idx, &mut cores);
            if let Some(debugger) = self.debugger.get() {
                debugger.offline(idx as usize);
            }
            // The guest powered this core off (CPU_OFF): park the thread until the next CPU_ON.
            let (tx, rx) = channel();
            self.starters.lock().unwrap()[idx as usize] = Some(tx);
            start = rx;
        }
    }

    fn run_loop(&self, vcpu: &Vcpu, idx: u32, cores: &mut crate::cores::Follow) {
        let mut idle_streak = 0u32;
        let mut offset = 0;
        let debugger = self.debugger.get();
        loop {
            cores.keep_up();
            let mut handed_in = false;
            loop {
                // The debugger's hold is the pause's too, but only the debugger can let one processor take a step.
                let debugging = debugger.is_some_and(|d| d.service(vcpu, idx as usize));
                if !debugging && !self.pause.is_held() {
                    break;
                }
                if self.pause.is_held() && !handed_in && self.capture.load(Ordering::Acquire) {
                    let state = CpuState::read(vcpu).expect("read the processor");
                    self.captured.lock().unwrap()[idx as usize] = Some(state);
                    handed_in = true;
                }
                if !debugging {
                    self.pause.wait();
                }
            }
            if self.pause.offset() != offset {
                offset = self.pause.offset();
                vcpu.set_vtimer_offset(offset).expect("hide the time spent paused");
            }
            crate::timing::mark_first_run();
            let exit = vcpu.run().expect("hv_vcpu_run");
            match exit.reason {
                HV_EXIT_REASON_EXCEPTION => {}
                HV_EXIT_REASON_CANCELED if idx == 0 && self.watchdog.swap(false, Ordering::Relaxed) => {
                    let g = |r| vcpu.get_sys_reg(r).unwrap_or(0);
                    let x = |n| vcpu.get_reg(HV_REG_X0 + n).unwrap_or(0);
                    eprintln!(
                        "[watchdog] pc={:#x} x0={:#x} x1={:#x} x2={:#x} x3={:#x}",
                        vcpu.get_reg(HV_REG_PC).unwrap_or(0),
                        x(0),
                        x(1),
                        x(2),
                        x(3)
                    );
                    eprintln!(
                        "[watchdog] fp={:#x} lr={:#x} sp={:#x}",
                        x(29),
                        x(30),
                        g(notvm_hv::ffi::HV_SYS_REG_SP_EL1)
                    );
                    eprintln!(
                        "[watchdog] ESR_EL1={:#x} FAR_EL1={:#x} ELR_EL1={:#x} SCTLR_EL1={:#x}",
                        g(notvm_hv::ffi::HV_SYS_REG_ESR_EL1),
                        g(notvm_hv::ffi::HV_SYS_REG_FAR_EL1),
                        g(notvm_hv::ffi::HV_SYS_REG_ELR_EL1),
                        g(notvm_hv::ffi::HV_SYS_REG_SCTLR_EL1)
                    );
                    self.end();
                    std::process::exit(2);
                }
                HV_EXIT_REASON_VTIMER_ACTIVATED | HV_EXIT_REASON_CANCELED => continue,
                r => panic!("cpu{idx}: unexpected exit reason {r}"),
            }
            let esr = exit.exception.syndrome;
            self.exits[((esr >> 26) & 63) as usize].fetch_add(1, Ordering::Relaxed);
            if esr >> 26 != 0x01 {
                idle_streak = 0;
            }
            match esr >> 26 {
                0x30..=0x35 | 0x3c if debugger.is_some() => {
                    let address = exit.exception.virtual_address;
                    if debugger.is_some_and(|d| d.exception(vcpu, idx as usize, esr, address)) {
                        self.hold_for_debugger();
                    }
                    continue;
                }
                0x01 => {
                    // WFI/WFE: the guest is idle. Sleep with exponential backoff (50us .. 1ms) instead of
                    // spinning; interrupts/timers are delivered by the in-kernel GIC on re-entry.
                    self.advance_pc(vcpu);
                    idle_streak = (idle_streak + 1).min(5);
                    std::thread::sleep(std::time::Duration::from_micros(50 << (idle_streak - 1).min(4)));
                }
                0x16 => {
                    // HVC: the return address already points past the instruction.
                    if self.psci(vcpu, idx) {
                        return;
                    }
                }
                0x17 => {
                    // SMC (the conduit real firmware uses): a trapped SMC returns to the SMC itself, so skip it.
                    let stop = self.psci(vcpu, idx);
                    self.advance_pc(vcpu);
                    if stop {
                        return;
                    }
                }
                0x18 => {
                    // Trapped system register access: the physical counter is answered, as are the registers of
                    // EL2 that the hypervisor leaves to us in a nested machine and the guest's debug registers while
                    // a debugger's points are in the processor's; the rest is RAZ/WI.
                    let kept = self.nested.then(|| el2_register(esr)).flatten();
                    let rt = ((esr >> 5) & 0x1f) as u32;
                    let read = esr & 1 == 1;
                    let written = (!read && rt != 31).then(|| vcpu.get_reg(HV_REG_X0 + rt).unwrap());
                    let write = (!read).then_some(written.unwrap_or(0));
                    let debug = debugger.and_then(|d| d.guest_register(idx as usize, trapped_register(esr), write));
                    if let Some(value) = debug {
                        if read && rt != 31 {
                            vcpu.set_reg(HV_REG_X0 + rt, value).unwrap();
                        }
                    } else if read {
                        if rt != 31 {
                            let value = kept.and_then(|r| vcpu.get_sys_reg(r).ok()).unwrap_or_else(|| {
                                // SAFETY: always succeeds.
                                sysreg_read(esr, unsafe { mach_absolute_time() }, offset)
                            });
                            vcpu.set_reg(HV_REG_X0 + rt, value).unwrap();
                        }
                    } else if let Some(register) = kept {
                        let value = written.unwrap_or(0);
                        // One the hypervisor does not have either is left alone, as before.
                        let _ = vcpu.set_sys_reg(register, value);
                    }
                    self.advance_pc(vcpu);
                }
                0x24 => self.mmio(vcpu, idx, &exit.exception),
                ec => {
                    let pc = vcpu.get_reg(HV_REG_PC).unwrap_or(0);
                    let problem = format!(
                        "cpu{idx}: unhandled exception class 0x{ec:x} esr=0x{esr:x} pc=0x{pc:x} far=0x{:x}",
                        exit.exception.virtual_address
                    );
                    eprintln!("{problem}");
                    crate::crash::fault(&problem, vcpu.id());
                    self.end();
                    std::process::exit(1);
                }
            }
            if debugger.is_some_and(|d| d.instruction_done(vcpu, idx as usize)) {
                self.hold_for_debugger();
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
            return self.mmio_decoded(vcpu, idx, addr);
        }
        if self.trace_mmio && write && addr == crate::boot::UART_BASE {
            // Dump EL1 fault state when the guest prints an exception banner (firmware debugging aid).
            static TAIL: Mutex<String> = Mutex::new(String::new());
            let mut t = TAIL.lock().unwrap();
            t.push(vcpu.get_reg(HV_REG_X0 + srt).unwrap_or(0) as u8 as char);
            if t.len() > 64 {
                let cut = t.len() - 32;
                t.drain(..cut);
            }
            if t.ends_with("Exception at 0x") {
                let g = |r| vcpu.get_sys_reg(r).unwrap_or(0);
                eprintln!(
                    "\n[dump] ESR_EL1={:#x} FAR_EL1={:#x} ELR_EL1={:#x} SPSR_EL1={:#x}",
                    g(notvm_hv::ffi::HV_SYS_REG_ESR_EL1),
                    g(notvm_hv::ffi::HV_SYS_REG_FAR_EL1),
                    g(notvm_hv::ffi::HV_SYS_REG_ELR_EL1),
                    g(notvm_hv::ffi::HV_SYS_REG_SPSR_EL1)
                );
                eprintln!(
                    "[dump] SCTLR_EL1={:#x} TCR_EL1={:#x} TTBR0_EL1={:#x}",
                    g(notvm_hv::ffi::HV_SYS_REG_SCTLR_EL1),
                    g(notvm_hv::ffi::HV_SYS_REG_TCR_EL1),
                    g(notvm_hv::ffi::HV_SYS_REG_TTBR0_EL1)
                );
            }
        }
        if self.trace_mmio && addr != crate::boot::UART_BASE {
            eprintln!(
                "[mmio] cpu{idx} {} 0x{addr:x} size {size} pc=0x{:x}",
                if write { "W" } else { "R" },
                vcpu.get_reg(HV_REG_PC).unwrap_or(0)
            );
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

    /// An access the CPU did not describe: fetch the instruction and do what it says.
    fn mmio_decoded(&self, vcpu: &Vcpu, idx: u32, addr: u64) {
        let pc = vcpu.get_reg(HV_REG_PC).unwrap_or(0);
        let sys = |r| vcpu.get_sys_reg(r).unwrap_or(0);
        let [sctlr, tcr, ttbr0, ttbr1] = translation_registers(vcpu.get_reg(HV_REG_CPSR).unwrap_or(0));
        let translation = Translation { sctlr: sys(sctlr), tcr: sys(tcr), ttbr0: sys(ttbr0), ttbr1: sys(ttbr1) };
        let read = |a| self.ram.contains(a, 8).then(|| self.ram.read_u64(a));
        let instruction = translation.physical(pc, read).filter(|&pa| self.ram.contains(pa, 4)).map(|pa| {
            let mut word = [0u8; 4];
            self.ram.read(pa, &mut word);
            u32::from_le_bytes(word)
        });
        let Some(access) = instruction.and_then(emulate::decode) else {
            eprintln!("cpu{idx}: cannot emulate MMIO at 0x{addr:x} pc=0x{pc:x} instruction={instruction:x?}");
            self.end();
            std::process::exit(1);
        };
        let size = access.size;
        let mask = if size == 8 { u64::MAX } else { (1u64 << (size * 8)) - 1 };
        for (i, &reg) in access.regs.iter().flatten().enumerate() {
            let at = addr + (i * size) as u64;
            // Register 31 reads as zero and ignores writes.
            if !access.load {
                let v = if reg == 31 { 0 } else { vcpu.get_reg(HV_REG_X0 + reg).unwrap() };
                if !self.bus.write(at, size, v & mask) {
                    eprintln!("cpu{idx}: write to unmapped 0x{at:x}");
                }
                continue;
            }
            let mut v = self.bus.read(at, size).unwrap_or(0) & mask;
            if let Some(wide) = access.signed {
                let unused = 64 - size * 8;
                v = (((v << unused) as i64) >> unused) as u64;
                if !wide {
                    v &= 0xffff_ffff;
                }
            }
            if reg != 31 {
                vcpu.set_reg(HV_REG_X0 + reg, v).unwrap();
            }
        }
        if let Some((reg, delta)) = access.writeback {
            let base = vcpu.get_reg(HV_REG_X0 + reg).unwrap();
            vcpu.set_reg(HV_REG_X0 + reg, base.wrapping_add_signed(delta)).unwrap();
        }
        self.advance_pc(vcpu);
    }

    /// Handle an HVC call. Returns true if this vCPU should stop running.
    fn psci(&self, vcpu: &Vcpu, _idx: u32) -> bool {
        let get = |n: u32| vcpu.get_reg(HV_REG_X0 + n).unwrap();
        let func = get(0) & 0xffff_ffff;
        let ret = match func {
            PSCI_VERSION => 0x0001_0000, // 1.0
            PSCI_CPU_ON_32 | PSCI_CPU_ON_64 => {
                let narrow = func == PSCI_CPU_ON_32;
                let word = |v: u64| if narrow { v & 0xffff_ffff } else { v };
                match topology::cpu_of_mpidr(word(get(1))) {
                    Some(cpu) => {
                        let done = self.cpu_on(cpu as usize, word(get(2)), word(get(3)));
                        if done == PSCI_SUCCESS {
                            crate::debug!("psci", "cpu {cpu} on");
                        }
                        done
                    }
                    None => PSCI_INVALID_PARAMS,
                }
            }
            // 0 = on, 1 = off. A core is off exactly while it waits for CPU_ON.
            PSCI_AFFINITY_INFO_64 => {
                match topology::cpu_of_mpidr(get(1))
                    .and_then(|cpu| self.starters.lock().unwrap().get(cpu as usize).map(Option::is_some))
                {
                    Some(off) => u64::from(off),
                    None => PSCI_INVALID_PARAMS,
                }
            }
            PSCI_MIGRATE_INFO_TYPE => 2, // no migration needed
            PSCI_FEATURES => match get(1) & 0xffff_ffff {
                PSCI_VERSION | PSCI_CPU_ON_32 | PSCI_CPU_ON_64 | PSCI_SYSTEM_OFF | PSCI_SYSTEM_RESET | PSCI_CPU_OFF
                | SMCCC_VERSION => 0,
                _ => PSCI_NOT_SUPPORTED,
            },
            PSCI_CPU_OFF => return true,
            SMCCC_VERSION => 0x0001_0001, // SMC Calling Convention 1.1
            TRNG_VERSION => 0x0001_0000,
            TRNG_FEATURES => match get(1) & 0xffff_ffff {
                TRNG_VERSION | TRNG_FEATURES | TRNG_GET_UUID | TRNG_RND32 | TRNG_RND64 => 0,
                _ => PSCI_NOT_SUPPORTED,
            },
            TRNG_GET_UUID => {
                // A fixed vendor-neutral UUID (not a hypervisor identifier).
                for (i, w) in [0x3d7f_a1c9u64, 0x6b02_4e58, 0x91ad_c4f3, 0x27e8_5b0d].iter().enumerate() {
                    vcpu.set_reg(HV_REG_X0 + i as u32, *w).unwrap();
                }
                return false;
            }
            TRNG_RND32 | TRNG_RND64 => {
                let mut b = [0u8; 24];
                unsafe { libc::getentropy(b.as_mut_ptr() as *mut _, b.len()) };
                let w = |i: usize| u64::from_le_bytes(b[i * 8..i * 8 + 8].try_into().unwrap());
                let mask = if func == TRNG_RND32 { 0xffff_ffff } else { u64::MAX };
                vcpu.set_reg(HV_REG_X0 + 1, w(0) & mask).unwrap();
                vcpu.set_reg(HV_REG_X0 + 2, w(1) & mask).unwrap();
                vcpu.set_reg(HV_REG_X0 + 3, w(2) & mask).unwrap();
                vcpu.set_reg(HV_REG_X0, 0).unwrap();
                return false;
            }
            PSCI_SYSTEM_OFF | PSCI_SYSTEM_RESET => {
                crate::debug!("psci", "system {}", if func == PSCI_SYSTEM_RESET { "reset" } else { "off" });
                self.print_stats();
                self.end();
                // Either way the process ends; the exit code tells the supervisor whether to start a new VM.
                std::process::exit(if func == PSCI_SYSTEM_RESET { reset_exit_code() } else { 0 });
            }
            _ => {
                crate::debug_limited!(10, "psci", "a call notvm does not have: {func:#x}");
                PSCI_NOT_SUPPORTED
            }
        };
        vcpu.set_reg(HV_REG_X0, ret).unwrap();
        false
    }
}

/// The state a processor begins in: the guest's own level (EL1) or, with nested virtualization, the hypervisor's
/// (EL2), either way on its own stack pointer and with interrupts masked.
fn start_cpsr(nested: bool) -> u64 {
    if nested {
        0x3c9 // EL2h
    } else {
        0x3c5 // EL1h
    }
}

/// The registers that say how a processor in state `cpsr` translates addresses: SCTLR, TCR, TTBR0 and TTBR1. Code at
/// EL2 has its own. A nested guest is not offered VHE, so there TCR_EL2 has T0SZ and TG0 where TCR_EL1 does, and only
/// the low half of the addresses is translated.
fn translation_registers(cpsr: u64) -> [u16; 4] {
    if (cpsr >> 2) & 3 == 2 {
        [HV_SYS_REG_SCTLR_EL2, HV_SYS_REG_TCR_EL2, HV_SYS_REG_TTBR0_EL2, HV_SYS_REG_TTBR1_EL2]
    } else {
        [HV_SYS_REG_SCTLR_EL1, HV_SYS_REG_TCR_EL1, HV_SYS_REG_TTBR0_EL1, HV_SYS_REG_TTBR1_EL1]
    }
}

/// The hypervisor's name for the system register that the syndrome `esr` of a trapped access is about.
fn trapped_register(esr: u64) -> u16 {
    let (op0, op2, op1) = ((esr >> 20) & 3, (esr >> 17) & 7, (esr >> 14) & 7);
    let (crn, crm) = ((esr >> 10) & 15, (esr >> 1) & 15);
    (op0 << 14 | op1 << 11 | crn << 7 | crm << 3 | op2) as u16
}

/// The hypervisor's name for the register of EL2 that the syndrome `esr` of a trapped access is about, if it is one
/// (op0 3, op1 4). The hypervisor holds these for a nested machine but hands their accesses to us: Linux sets
/// CNTHCTL_EL2 at boot to let EL1 use the physical timer, and hangs if that is lost.
fn el2_register(esr: u64) -> Option<u16> {
    let register = trapped_register(esr);
    // Op0 3 and op1 4.
    (register >> 11 == 3 << 3 | 4).then_some(register)
}

/// What a trapped system register read gives, for the syndrome `esr`. The physical counter reads as the virtual one
/// does (the host's less `offset`), as on a real machine, where firmware leaves no difference between them; zero there
/// would be a clock that does not run. Every other register reads as zero.
fn sysreg_read(esr: u64, host_counter: u64, offset: u64) -> u64 {
    // Op0, Op2, Op1, CRn and CRm, without the register read into and the direction.
    const fn sysreg(op0: u64, op1: u64, crn: u64, crm: u64, op2: u64) -> u64 {
        (op0 << 20) | (op2 << 17) | (op1 << 14) | (crn << 10) | (crm << 1)
    }
    const WHICH: u64 = sysreg(3, 7, 15, 15, 7);
    const CNTPCT_EL0: u64 = sysreg(3, 3, 14, 0, 1);
    /// The same counter, read in order with the instructions around it (FEAT_ECV).
    const CNTPCTSS_EL0: u64 = sysreg(3, 3, 14, 0, 5);
    match esr & WHICH {
        CNTPCT_EL0 | CNTPCTSS_EL0 => host_counter.wrapping_sub(offset),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(halted: bool) -> (Machine, Arc<Debugger>) {
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let machine = Machine::new(Bus::default(), ram.clone(), Box::new(|| {}));
        let debugger = Arc::new(Debugger::new(1, ram, halted));
        machine.attach_debugger(debugger.clone());
        (machine, debugger)
    }

    #[test]
    fn a_trapped_physical_counter_reads_as_the_virtual_one() {
        // The syndromes of `mrs x7, <register>`: class 0x18, the register's encoding, and the read bit.
        let trap = |op0: u64, op1: u64, crn: u64, crm: u64, op2: u64| {
            (0x18 << 26) | (op0 << 20) | (op2 << 17) | (op1 << 14) | (crn << 10) | (7 << 5) | (crm << 1) | 1
        };
        assert_eq!(sysreg_read(trap(3, 3, 14, 0, 1), 1000, 300), 700); // CNTPCT_EL0
        assert_eq!(sysreg_read(trap(3, 3, 14, 0, 5), 1000, 300), 700); // CNTPCTSS_EL0
        assert_eq!(sysreg_read(trap(3, 3, 14, 2, 1), 1000, 300), 0); // CNTP_CTL_EL0, the timer, stays RAZ
        assert_eq!(sysreg_read(trap(3, 0, 0, 0, 0), 1000, 300), 0);
    }

    #[test]
    fn nested_processors_begin_at_el2_and_are_translated_by_its_registers() {
        assert_eq!((start_cpsr(false), start_cpsr(true)), (0x3c5, 0x3c9));
        assert_eq!(translation_registers(start_cpsr(false))[0], HV_SYS_REG_SCTLR_EL1);
        assert_eq!(translation_registers(start_cpsr(true))[2], HV_SYS_REG_TTBR0_EL2);
        assert_eq!(translation_registers(0)[3], HV_SYS_REG_TTBR1_EL1); // a program, at EL0
    }

    #[test]
    fn a_trapped_register_of_el2_is_known_by_the_hypervisors_name() {
        // The syndrome seen for `msr cnthctl_el2, x0` under Linux, and one for a register of EL1 (LORC_EL1).
        assert_eq!(el2_register(0x6231_3802), Some(0xe708));
        assert_eq!(el2_register(0x6236_2be8), None);
        // MDSCR_EL1 (op0 2, CRm 2, op2 2) and DBGWCR3_EL1 (CRm 3, op2 7).
        assert_eq!(trapped_register(2 << 20 | 2 << 17 | 2 << 1), 0x8012);
        assert_eq!(trapped_register(2 << 20 | 7 << 17 | 3 << 1), 0x801f);
    }

    #[test]
    fn a_nested_machine_is_not_suspended() {
        let (machine, debugger) = machine(false);
        let machine = machine.nested();
        assert!(machine.suspend(&|| {}).unwrap_err().contains("--nested"));
        assert!(!machine.paused());
        assert!(debugger.attach());
        // Giving up on it must not set a paused machine going.
        machine.pause();
        machine.abandon_suspend();
        assert!(machine.paused());
    }

    #[test]
    fn a_debugger_that_lets_go_first_leaves_nothing_held() {
        // A processor halted them for a breakpoint, and the debugger went away and let them go before the
        // processor's thread came to hold them.
        let (machine, _) = machine(true);
        machine.debug_go(None);
        machine.hold_for_debugger();
        assert!(!machine.paused());
        // Halted by the debugger itself, they are held until it lets them go.
        machine.debug_stop();
        assert!(machine.paused());
        machine.debug_go(None);
        assert!(!machine.paused());
    }

    #[test]
    fn a_debugger_is_let_in_again_when_a_suspend_is_given_up() {
        let (machine, debugger) = machine(false);
        debugger.shut_out().unwrap();
        assert!(!debugger.attach());
        machine.abandon_suspend();
        assert!(debugger.attach());
        assert!(machine.suspend(&|| {}).is_err());
    }
}
