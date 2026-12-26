//! The processor's local APIC with its timer. So far nothing is behind its registers.
//!
//! Uses nothing of std: in step X2 it moves into the runtime beside the translated code.

/// Times are in nanoseconds, which are ticks of the time-stamp counter too.
#[derive(Debug, Default)]
pub struct Lapic {}

impl Lapic {
    /// As after a reset, for the processor with this number.
    pub fn new(_id: u8) -> Lapic {
        Lapic {}
    }

    /// The 32-bit register at an offset into its page.
    pub fn read(&mut self, _offset: u16, _now: u64) -> u32 {
        0
    }

    /// Answers with the vector whose level-triggered interrupt this ended, for the I/O APIC.
    pub fn write(&mut self, _offset: u16, _value: u32, _now: u64) -> Option<u8> {
        None
    }

    /// The time the deadline timer waits for (the machine turns it from and to IA32_TSC_DEADLINE).
    pub fn deadline(&self) -> Option<u64> {
        None
    }

    pub fn set_deadline(&mut self, _at: Option<u64>) {}

    /// When its timer expires next, in whatever mode it is.
    pub fn next(&self) -> Option<u64> {
        None
    }

    /// It is `now`: raise what has expired.
    pub fn tick(&mut self, _now: u64) {}

    /// A fixed interrupt arrives.
    pub fn accept(&mut self, _vector: u8, _level: bool) {}

    /// The vector to give the processor, if one is above its priority.
    pub fn pending(&self) -> Option<u8> {
        None
    }

    /// The processor takes [`Lapic::pending`]: from now on it is in service.
    pub fn take(&mut self) -> Option<u8> {
        None
    }

    /// The task priority, all eight bits; CR8 is its upper half.
    pub fn priority(&self) -> u8 {
        0
    }

    pub fn set_priority(&mut self, _value: u8) {}
}
