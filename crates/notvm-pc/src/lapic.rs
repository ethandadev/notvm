//! The processor's local APIC with its timer, in xAPIC mode, as Intel's manual volume 3 has it in the
//! chapter "Advanced Programmable Interrupt Controller (APIC)", for a machine with one processor.
//!
//! An IPI to this processor arrives; one to any other goes nowhere, and its delivery status is idle at
//! once. NMI, SMI, INIT and start-up IPIs are dropped. Nothing is behind LINT0, LINT1, the thermal
//! sensor or the performance counters, so their entries are only kept. The timer counts at 1 GHz, the
//! crystal's rate of CPUID leaf 0x15, over its divider.
//!
//! Uses nothing of std: in step X2 it moves into the runtime beside the translated code.

const ID: u16 = 0x20;
const VERSION: u16 = 0x30;
const TPR: u16 = 0x80;
const APR: u16 = 0x90;
const PPR: u16 = 0xa0;
const EOI: u16 = 0xb0;
const RRD: u16 = 0xc0;
const LDR: u16 = 0xd0;
const DFR: u16 = 0xe0;
const SVR: u16 = 0xf0;
const ISR: u16 = 0x100;
const TMR: u16 = 0x180;
const IRR: u16 = 0x200;
const ESR: u16 = 0x280;
const ICR_LOW: u16 = 0x300;
const ICR_HIGH: u16 = 0x310;
const LVT_TIMER: u16 = 0x320;
const LVT_ERROR: u16 = 0x370;
const INITIAL_COUNT: u16 = 0x380;
const CURRENT_COUNT: u16 = 0x390;
const DIVIDE: u16 = 0x3e0;

/// Version 0x14, an integrated APIC, with six entries in the local vector table.
const VERSION_VALUE: u32 = 0x14 | 5 << 16;
const MASKED: u32 = 1 << 16;
const PERIODIC: u32 = 1;
const TSC_DEADLINE: u32 = 2;
/// SVR's bit that switches the APIC on.
const ENABLED: u32 = 1 << 8;

/// The bits that can be written in each entry of the local vector table, from the timer's to the error's:
/// timer, thermal sensor, performance counters, LINT0, LINT1, error.
const LVT_BITS: [u32; 6] = [0x7_00ff, 0x1_07ff, 0x1_07ff, 0x1_a7ff, 0x1_a7ff, 0x1_00ff];

const SEND_ILLEGAL_VECTOR: u32 = 1 << 5;
const RECEIVE_ILLEGAL_VECTOR: u32 = 1 << 6;
const ILLEGAL_REGISTER: u32 = 1 << 7;

/// 256 bits, one for each vector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Vectors([u32; 8]);

impl Vectors {
    fn get(&self, v: u8) -> bool {
        self.0[usize::from(v / 32)] & 1 << (v % 32) != 0
    }

    fn put(&mut self, v: u8, on: bool) {
        let bit = 1 << (v % 32);
        let word = &mut self.0[usize::from(v / 32)];
        *word = if on { *word | bit } else { *word & !bit };
    }

    fn highest(&self) -> Option<u8> {
        let (at, word) = self.0.iter().enumerate().rev().find(|(_, &word)| word != 0)?;
        Some((at * 32) as u8 + (31 - word.leading_zeros()) as u8)
    }
}

/// Times are in nanoseconds, which are ticks of the time-stamp counter too.
#[derive(Debug)]
pub struct Lapic {
    id: u8,
    tpr: u8,
    ldr: u32,
    dfr: u32,
    svr: u32,
    isr: Vectors,
    tmr: Vectors,
    irr: Vectors,
    /// What ESR reads, and the errors met since it was last written.
    esr: u32,
    errors: u32,
    icr: [u32; 2],
    lvt: [u32; 6],
    initial: u32,
    divide: u32,
    /// When the count reaches zero.
    expiry: Option<u64>,
    deadline: Option<u64>,
}

impl Default for Lapic {
    fn default() -> Lapic {
        Lapic::new(0)
    }
}

impl Lapic {
    /// As after a reset, for the processor with this number.
    pub fn new(id: u8) -> Lapic {
        Lapic {
            id,
            tpr: 0,
            ldr: 0,
            dfr: !0,
            svr: 0xff,
            isr: Vectors::default(),
            tmr: Vectors::default(),
            irr: Vectors::default(),
            esr: 0,
            errors: 0,
            icr: [0; 2],
            lvt: [MASKED; 6],
            initial: 0,
            divide: 0,
            expiry: None,
            deadline: None,
        }
    }

    /// The 32-bit register at an offset into its page.
    pub fn read(&mut self, offset: u16, now: u64) -> u32 {
        self.tick(now);
        if offset & 0xf != 0 {
            return 0;
        }
        match offset {
            ID => u32::from(self.id) << 24,
            VERSION => VERSION_VALUE,
            TPR => self.tpr.into(),
            APR | EOI | RRD => 0,
            PPR => self.processor_priority().into(),
            LDR => self.ldr,
            DFR => self.dfr,
            SVR => self.svr,
            ISR..TMR => self.isr.0[usize::from((offset - ISR) / 16)],
            TMR..IRR => self.tmr.0[usize::from((offset - TMR) / 16)],
            IRR..ESR => self.irr.0[usize::from((offset - IRR) / 16)],
            ESR => self.esr,
            ICR_LOW => self.icr[0],
            ICR_HIGH => self.icr[1],
            LVT_TIMER..=LVT_ERROR => self.lvt[usize::from((offset - LVT_TIMER) / 16)],
            INITIAL_COUNT => self.initial,
            CURRENT_COUNT => self.current(now),
            DIVIDE => self.divide,
            _ => {
                self.error(ILLEGAL_REGISTER);
                0
            }
        }
    }

    /// Answers with the vector whose level-triggered interrupt this ended, for the I/O APIC.
    pub fn write(&mut self, offset: u16, value: u32, now: u64) -> Option<u8> {
        self.tick(now);
        if offset & 0xf != 0 {
            return None;
        }
        match offset {
            TPR => self.tpr = value as u8,
            EOI => return self.end(),
            LDR => self.ldr = value & 0xff00_0000,
            DFR => self.dfr = value | 0x0fff_ffff,
            SVR => {
                self.svr = value & 0x3ff;
                if !self.enabled() {
                    self.lvt.iter_mut().for_each(|entry| *entry |= MASKED);
                }
            }
            ESR => self.esr = core::mem::take(&mut self.errors),
            ICR_LOW => {
                // Delivery status is read only, and always idle.
                self.icr[0] = value & 0x000c_cfff;
                self.send();
            }
            ICR_HIGH => self.icr[1] = value & 0xff00_0000,
            LVT_TIMER..=LVT_ERROR => {
                let n = usize::from((offset - LVT_TIMER) / 16);
                let was = self.mode();
                self.lvt[n] = value & LVT_BITS[n] | if self.enabled() { 0 } else { MASKED };
                // Going to or from deadline mode stops the timer.
                if n == 0 && (was == TSC_DEADLINE) != (self.mode() == TSC_DEADLINE) {
                    (self.initial, self.expiry, self.deadline) = (0, None, None);
                }
            }
            INITIAL_COUNT => {
                if self.mode() != TSC_DEADLINE {
                    self.initial = value;
                    self.expiry = (value != 0).then(|| now.saturating_add(u64::from(value) * self.divisor()));
                }
            }
            DIVIDE => {
                let left = self.current(now);
                self.divide = value & 0b1011;
                if self.expiry.is_some() {
                    self.expiry = Some(now.saturating_add(u64::from(left) * self.divisor()));
                }
            }
            // Read only.
            ID | VERSION | APR | PPR | RRD | CURRENT_COUNT => {}
            ISR..ESR => {}
            _ => self.error(ILLEGAL_REGISTER),
        }
        None
    }

    /// The time the deadline timer waits for (the machine turns it from and to IA32_TSC_DEADLINE).
    pub fn deadline(&self) -> Option<u64> {
        self.deadline
    }

    /// Arm the deadline timer, or with `None` disarm it. Outside deadline mode nothing happens.
    pub fn set_deadline(&mut self, at: Option<u64>) {
        if self.mode() == TSC_DEADLINE {
            self.deadline = at;
        }
    }

    /// When its timer expires next, in whatever mode it is, if that will raise an interrupt.
    pub fn next(&self) -> Option<u64> {
        if self.lvt[0] & MASKED != 0 {
            return None;
        }
        self.expiry.or(self.deadline)
    }

    /// It is `now`: raise what has expired.
    pub fn tick(&mut self, now: u64) {
        if self.deadline.is_some_and(|at| at <= now) {
            self.deadline = None;
            self.local(0);
        }
        if let Some(at) = self.expiry.filter(|&at| at <= now) {
            let period = u64::from(self.initial) * self.divisor();
            self.expiry =
                (self.mode() == PERIODIC).then(|| at.saturating_add(((now - at) / period + 1).saturating_mul(period)));
            self.local(0);
        }
    }

    /// A fixed interrupt arrives. A switched-off APIC does not hear it.
    pub fn accept(&mut self, vector: u8, level: bool) {
        if !self.enabled() {
            return;
        }
        if vector < 16 {
            self.error(RECEIVE_ILLEGAL_VECTOR);
            return;
        }
        self.irr.put(vector, true);
        self.tmr.put(vector, level);
    }

    /// A message arrives, a device's write to this APIC's range of addresses. The trigger mode is not looked at:
    /// what PCI functions send has none but edge.
    pub fn message(&mut self, address: u64, data: u32) {
        let logical = address & 1 << 2 != 0;
        // Fixed, or lowest priority among a set that this processor may be all of.
        if address >> 20 == 0xfee && data >> 8 & 7 <= 1 && self.addressed((address >> 12) as u8, logical) {
            self.accept(data as u8, false);
        }
    }

    /// The vector to give the processor, if one is above its priority.
    pub fn pending(&self) -> Option<u8> {
        self.irr.highest().filter(|&v| v >> 4 > self.processor_priority() >> 4)
    }

    /// The processor takes [`Lapic::pending`]: from now on it is in service.
    pub fn take(&mut self) -> Option<u8> {
        let vector = self.pending()?;
        self.irr.put(vector, false);
        self.isr.put(vector, true);
        Some(vector)
    }

    /// The task priority, all eight bits; CR8 is its upper half.
    pub fn priority(&self) -> u8 {
        self.tpr
    }

    pub fn set_priority(&mut self, value: u8) {
        self.tpr = value;
    }

    /// Whether SVR has switched it on.
    pub fn enabled(&self) -> bool {
        self.svr & ENABLED != 0
    }

    /// Whether a message with this destination, physical or logical, is for this APIC.
    pub fn addressed(&self, destination: u8, logical: bool) -> bool {
        if !logical {
            return destination == self.id || destination == 0xff;
        }
        let ldr = (self.ldr >> 24) as u8;
        if self.dfr >> 28 == 0xf {
            // The flat model: any bit in common.
            destination & ldr != 0
        } else {
            // The cluster model: the same cluster, or all of them, and a bit in common within it.
            (destination >> 4 == ldr >> 4 || destination >> 4 == 0xf) && destination & ldr & 0xf != 0
        }
    }

    fn processor_priority(&self) -> u8 {
        let service = self.isr.highest().unwrap_or(0) & 0xf0;
        if self.tpr & 0xf0 >= service {
            self.tpr
        } else {
            service
        }
    }

    fn end(&mut self) -> Option<u8> {
        let vector = self.isr.highest()?;
        self.isr.put(vector, false);
        self.tmr.get(vector).then_some(vector)
    }

    /// Send what the interrupt command register says.
    fn send(&mut self) {
        let [low, high] = self.icr;
        let vector = low as u8;
        // Fixed, or lowest priority among a set that this processor may be all of.
        if low >> 8 & 7 > 1 {
            return;
        }
        if vector < 16 {
            self.error(SEND_ILLEGAL_VECTOR);
            return;
        }
        let here = match low >> 18 & 3 {
            0 => self.addressed((high >> 24) as u8, low & 1 << 11 != 0),
            // To self, and to all including self.
            1 | 2 => true,
            _ => false,
        };
        if here {
            self.accept(vector, false);
        }
    }

    fn mode(&self) -> u32 {
        self.lvt[0] >> 17 & 3
    }

    fn divisor(&self) -> u64 {
        // Bits 3, 1 and 0: 2, 4, 8 and so on to 128, and last 1.
        let code = (self.divide >> 1 & 4) | (self.divide & 3);
        1 << ((code + 1) & 7)
    }

    fn current(&self, now: u64) -> u32 {
        self.expiry.map_or(0, |at| at.saturating_sub(now).div_ceil(self.divisor()) as u32)
    }

    /// Raise the interrupt of an entry of the local vector table, unless it is masked.
    fn local(&mut self, entry: usize) {
        if self.lvt[entry] & MASKED == 0 {
            self.accept(self.lvt[entry] as u8, false);
        }
    }

    fn error(&mut self, bit: u32) {
        let new = self.errors & bit == 0;
        self.errors |= bit;
        // Once for each kind of error until ESR is written, so that an error entry with an illegal
        // vector ends here.
        if new {
            self.local(5);
        }
    }
}
