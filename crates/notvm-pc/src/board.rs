//! The chips together: which address and port is whose, and how their lines reach the processor.

use std::sync::Arc;

use notvm_x86::Signals;

use crate::cmos::Cmos;
use crate::ioapic::IoApic;
use crate::lapic::Lapic;
use crate::map;
use crate::power::Power;
use crate::uart::Uart;

const TSC_DEADLINE: u32 = 0x6e0;

pub struct Board {
    pub lapic: Lapic,
    pub ioapic: IoApic,
    pub uart: Uart,
    pub cmos: Cmos,
    pub power: Power,
    /// The task priority's register was written, so it is newer than CR8.
    pub priority_written: bool,
    signals: Arc<Signals>,
}

impl Board {
    /// `started` is the time of day at time 0, in seconds since 1970.
    pub fn new(signals: Arc<Signals>, started: u64) -> Board {
        Board {
            lapic: Lapic::new(0),
            ioapic: IoApic::new(),
            uart: Uart::new(),
            cmos: Cmos::new(started),
            power: Power::new(),
            priority_written: false,
            signals,
        }
    }

    /// Bring the lines to the I/O APIC, what it sends to the local APIC, and tell the engine. To be called
    /// after anything that may have changed a chip.
    pub fn settle(&mut self) {
        self.ioapic.set(map::COM1_LINE, self.uart.line(), &mut self.lapic);
        self.ioapic.set(map::SCI_LINE, self.power.line(), &mut self.lapic);
        if self.lapic.pending().is_some() {
            self.signals.raise(Signals::INTERRUPT);
        } else {
            self.signals.clear(Signals::INTERRUPT);
        }
    }

    /// Let the guest change a chip, and bring the engine out if the machine has to know: of a timer, of
    /// the task priority, which the processor holds as CR8 too, or of the end of the machine.
    fn change(&mut self, work: impl FnOnce(&mut Board, u64)) {
        let before = (self.lapic.next(), self.lapic.priority());
        work(self, self.signals.time());
        if (self.lapic.next(), self.lapic.priority()) != before || self.power.request().is_some() {
            self.signals.raise(Signals::LOOK);
        }
        self.settle();
    }

    /// Whether a chip is at a physical address.
    pub fn holds(at: u64) -> bool {
        [map::IOAPIC, map::LAPIC].iter().any(|&base| (base..base + map::CHIP_SIZE).contains(&at))
    }

    pub fn read(&mut self, at: u64, _size: u8) -> u64 {
        let (offset, now) = ((at % map::CHIP_SIZE) as u16, self.signals.time());
        let value = if at >= map::LAPIC { self.lapic.read(offset, now) } else { self.ioapic.read(offset) };
        // A read of a register that is not there raises the error interrupt.
        self.settle();
        value.into()
    }

    pub fn write(&mut self, at: u64, _size: u8, value: u64) {
        let (offset, value) = ((at % map::CHIP_SIZE) as u16, value as u32);
        // Also when the value is the old one: the engine has to come out before CR8 is written again.
        if at == map::LAPIC + 0x80 {
            self.priority_written = true;
            self.signals.raise(Signals::LOOK);
        }
        self.change(|b, now| {
            if at < map::LAPIC {
                b.ioapic.write(offset, value, &mut b.lapic);
            } else if let Some(vector) = b.lapic.write(offset, value, now) {
                b.ioapic.end(vector, &mut b.lapic);
            }
        });
    }

    /// Where nothing answers, a PC reads all ones: so Linux finds no 8259.
    pub fn input(&mut self, port: u16, size: u8) -> u32 {
        let now = self.signals.time();
        let value = if let Some(register) = within(port, map::COM1, 8) {
            self.uart.read(register as u8).into()
        } else if let Some(which) = within(port, map::CMOS, 2) {
            self.cmos.read(which as u8, now).into()
        } else if let Some(offset) = within(port, map::POWER, map::POWER_SIZE) {
            self.power.read(offset, size, now)
        } else {
            return !0;
        };
        // Reading takes a byte from the serial port, or ends its interrupt.
        self.settle();
        value
    }

    pub fn output(&mut self, port: u16, size: u8, value: u32) {
        self.change(|b, now| {
            if let Some(register) = within(port, map::COM1, 8) {
                b.uart.write(register as u8, value as u8);
            } else if let Some(which) = within(port, map::CMOS, 2) {
                b.cmos.write(which as u8, value as u8, now);
            } else if let Some(offset) = within(port, map::POWER, map::POWER_SIZE) {
                b.power.write(offset, size, value, now);
            }
        });
    }

    pub fn read_msr(&mut self, tsc: u64, number: u32) -> Option<u64> {
        let now = self.signals.time();
        // A deadline that has passed reads as zero, also when its interrupt is masked and nobody waited.
        self.lapic.tick(now);
        let left = |at: u64| tsc.wrapping_add(at.saturating_sub(now));
        (number == TSC_DEADLINE).then(|| self.lapic.deadline().map_or(0, left))
    }

    pub fn write_msr(&mut self, tsc: u64, number: u32, value: u64) -> bool {
        if number == TSC_DEADLINE {
            self.change(|b, now| {
                b.lapic.tick(now);
                let at = now.saturating_add(value.saturating_sub(tsc));
                b.lapic.set_deadline((value != 0).then_some(at));
            });
        }
        number == TSC_DEADLINE
    }
}

fn within(port: u16, base: u16, size: u16) -> Option<u16> {
    port.checked_sub(base).filter(|&offset| offset < size)
}
