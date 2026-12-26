//! The serial port as Linux's 8250 driver goes through it, the clock over its turns, and ACPI's registers.

use notvm_pc::cmos::Cmos;
use notvm_pc::power::{self, Power, Request};
use notvm_pc::uart::Uart;

const DATA: u8 = 0;
const IER: u8 = 1;
const IIR: u8 = 2;
const FCR: u8 = 2;
const LCR: u8 = 3;
const MCR: u8 = 4;
const LSR: u8 = 5;
const MSR: u8 = 6;
const SCRATCH: u8 = 7;

#[test]
fn autoconfig_finds_a_16550a() {
    let mut uart = Uart::new();
    // The interrupt enable register keeps four bits, so there is a port here.
    uart.write(IER, 0);
    assert_eq!(uart.read(IER) & 0x0f, 0);
    uart.write(IER, 0x0f);
    assert_eq!(uart.read(IER), 0x0f);
    uart.write(IER, 0xff);
    assert_eq!(uart.read(IER), 0x0f);
    uart.write(IER, 0);

    // Loopback: RTS and OUT2 come back as CTS and DCD.
    let mcr = uart.read(MCR);
    uart.write(MCR, 0x1a);
    assert_eq!(uart.read(MSR) & 0xf0, 0x90);
    uart.write(MCR, 0x15);
    assert_eq!(uart.read(MSR) & 0xf0, 0x60);
    uart.write(MCR, mcr);
    assert_eq!(uart.read(MSR) & 0xf0, 0xb0);

    // The offsets that other chips give a second meaning answer as before.
    uart.write(LCR, 0xbf);
    assert_ne!(uart.read(IIR), 0);
    uart.write(LCR, 0x80);
    uart.write(DATA, 0x34);
    uart.write(IER, 0x12);
    assert_eq!((uart.read(DATA), uart.read(IER)), (0x34, 0x12));
    uart.write(LCR, 0x03);
    assert_eq!((uart.read(LCR), uart.read(IER)), (0x03, 0));

    // Bits 6 and 7 of the identification say 16550A; bit 5 would say 16750.
    assert_eq!(uart.read(IIR), 0x01);
    uart.write(FCR, 0x21);
    assert_eq!(uart.read(IIR), 0xc1);
    uart.write(FCR, 0);
    assert_eq!(uart.read(IIR), 0x01);

    uart.write(SCRATCH, 0x5a);
    assert_eq!(uart.read(SCRATCH), 0x5a);
    assert!(uart.take_sent().is_empty());
}

#[test]
fn the_latch_of_a_new_port_is_not_zero() {
    let mut uart = Uart::new();
    uart.write(LCR, 0x80);
    // 115200 baud.
    assert_eq!((uart.read(DATA), uart.read(IER)), (1, 0));
}

#[test]
fn startup_and_the_handler() {
    let mut uart = Uart::new();
    uart.write(FCR, 0x07);
    uart.write(FCR, 0);
    for register in [LSR, DATA, IIR, MSR] {
        uart.read(register);
    }
    assert_ne!(uart.read(LSR), 0xff);
    uart.write(LCR, 0x03);
    uart.write(MCR, 0x0b);

    // Enabling the empty interrupt raises it; being told ends it. The driver's test for ports that
    // do not: LSR empty and an interrupt named.
    uart.write(IER, 0x02);
    assert!(uart.line());
    assert_eq!(uart.read(LSR), 0x60);
    assert_eq!(uart.read(IIR), 0x02);
    assert!(!uart.line());
    assert_eq!(uart.read(IIR), 0x01);
    // Enabling what is enabled does nothing; off and on again does.
    uart.write(IER, 0x02);
    assert!(!uart.line());
    uart.write(IER, 0);
    uart.write(IER, 0x02);
    assert!(uart.line());
    uart.read(IIR);

    // A write empties the register again at once.
    uart.write(DATA, b'h');
    uart.write(DATA, b'i');
    assert!(uart.line());
    assert_eq!(uart.take_sent(), b"hi");
    assert_eq!(uart.read(IIR), 0x02);
    assert!(!uart.line());
}

#[test]
fn received_data_and_its_trigger_level() {
    let mut uart = Uart::new();
    uart.write(FCR, 0x81); // Trigger at 8.
    uart.write(IER, 0x07);
    assert_eq!(uart.read(IIR), 0xc2);
    assert_eq!(uart.read(IIR), 0xc1);
    for byte in 0..7 {
        assert!(uart.receive(byte));
    }
    assert!(uart.line());
    assert_eq!(uart.read(IIR), 0xcc, "below the level: a character timeout");
    assert!(uart.receive(7));
    assert_eq!(uart.read(IIR), 0xc4);
    for byte in 8..16 {
        assert!(uart.receive(byte));
    }
    assert!(!uart.receive(16), "full");
    for byte in 0..16 {
        assert_eq!(uart.read(LSR), 0x61);
        assert_eq!(uart.read(DATA), byte);
    }
    assert_eq!(uart.read(LSR), 0x60);
    assert!(!uart.line());

    for (fcr, level) in [(0x01, 1), (0x41, 4), (0x81, 8), (0xc1, 14)] {
        uart.write(FCR, fcr | 0x02);
        for i in 1..=level {
            uart.receive(0);
            assert_eq!(uart.read(IIR), if i < level { 0xcc } else { 0xc4 });
        }
    }
    uart.write(FCR, 0x03);
    assert_eq!(uart.read(LSR), 0x60);

    // Without the FIFO there is room for one.
    uart.write(FCR, 0);
    assert!(uart.receive(1));
    assert!(!uart.receive(2));
    assert_eq!(uart.read(IIR), 0x04);
}

#[test]
fn loopback_and_the_order_of_interrupts() {
    let mut uart = Uart::new();
    uart.write(MCR, 0x10);
    uart.write(IER, 0x0f);
    assert!(!uart.receive(b'x'), "the outside is cut off");
    // Overrun without a FIFO: the newer byte stays.
    uart.write(DATA, 1);
    uart.write(DATA, 2);
    assert_eq!(uart.read(IIR), 0x06, "line status first");
    assert_eq!(uart.read(LSR), 0x63);
    assert_eq!(uart.read(LSR), 0x61);
    assert_eq!(uart.read(IIR), 0x04, "then data");
    assert_eq!(uart.read(DATA), 2);
    assert_eq!(uart.read(IIR), 0x02, "then the empty register");
    assert_eq!(uart.read(IIR), 0x00, "then the modem lines, gone in loopback");
    assert_eq!(uart.read(MSR), 0x0b);
    assert_eq!(uart.read(IIR), 0x01);
    assert!(uart.take_sent().is_empty());

    // A full FIFO keeps what it has.
    uart.write(FCR, 0x01);
    for byte in 0..17 {
        uart.write(DATA, byte);
    }
    assert_eq!(uart.read(LSR), 0x63);
    for byte in 0..16 {
        assert_eq!(uart.read(DATA), byte);
    }
    assert_eq!(uart.read(LSR), 0x60);
}

const SECOND: u64 = 1_000_000_000;

fn get(cmos: &mut Cmos, index: u8, now: u64) -> u8 {
    cmos.write(0, index, now);
    cmos.read(1, now)
}

fn put(cmos: &mut Cmos, index: u8, value: u8, now: u64) {
    cmos.write(0, index, now);
    cmos.write(1, value, now);
}

/// Century, year, month, day, weekday, hour, minute, second.
fn clock(cmos: &mut Cmos, now: u64) -> [u8; 8] {
    [0x32, 9, 8, 7, 6, 4, 2, 0].map(|index| get(cmos, index, now))
}

#[test]
fn the_clock_over_midnight_a_leap_day_and_a_century() {
    // 31 December 1999, 23:59:59, a Friday.
    let mut cmos = Cmos::new(946_684_799);
    assert_eq!(clock(&mut cmos, 0), [0x19, 0x99, 0x12, 0x31, 6, 0x23, 0x59, 0x59]);
    assert_eq!(clock(&mut cmos, SECOND), [0x20, 0x00, 0x01, 0x01, 7, 0x00, 0x00, 0x00]);
    // 28 February 2028, 23:59:59, a Monday.
    let mut cmos = Cmos::new(1_835_395_199);
    assert_eq!(clock(&mut cmos, 0), [0x20, 0x28, 0x02, 0x28, 2, 0x23, 0x59, 0x59]);
    assert_eq!(clock(&mut cmos, SECOND), [0x20, 0x28, 0x02, 0x29, 3, 0x00, 0x00, 0x00]);
    assert_eq!(clock(&mut cmos, 86_401 * SECOND), [0x20, 0x28, 0x03, 0x01, 4, 0x00, 0x00, 0x00]);
    // 2100 is not a leap year.
    let mut cmos = Cmos::new(4_107_542_399);
    assert_eq!(clock(&mut cmos, 0)[..4], [0x21, 0x00, 0x02, 0x28]);
    assert_eq!(clock(&mut cmos, SECOND)[..4], [0x21, 0x00, 0x03, 0x01]);
}

#[test]
fn the_clock_can_be_set() {
    let mut cmos = Cmos::new(946_684_799);
    // As Linux does: hold it, write, let go.
    put(&mut cmos, 0x0b, 0x82, 0);
    for (index, value) in [(0x32, 0x20), (9, 0x26), (8, 0x12), (7, 0x26), (4, 0x14), (2, 0x30), (0, 0x45)] {
        put(&mut cmos, index, value, 0);
    }
    assert_eq!(clock(&mut cmos, 5 * SECOND), [0x20, 0x26, 0x12, 0x26, 7, 0x14, 0x30, 0x45], "held");
    put(&mut cmos, 0x0b, 0x02, 5 * SECOND);
    assert_eq!(clock(&mut cmos, 6 * SECOND)[5..], [0x14, 0x30, 0x46]);
    // One register at a time, without holding.
    put(&mut cmos, 4, 0x09, 6 * SECOND);
    assert_eq!(clock(&mut cmos, 6 * SECOND)[5..], [0x09, 0x30, 0x46]);
}

#[test]
fn the_registers_and_the_memory() {
    let mut cmos = Cmos::new(0);
    assert_eq!(get(&mut cmos, 0x0a, 0), 0x26);
    assert_eq!(get(&mut cmos, 0x0a, SECOND - 100_000), 0xa6, "about to update");
    assert_eq!(get(&mut cmos, 0x0a, SECOND), 0x26);
    assert_eq!(get(&mut cmos, 0x0b, 0), 0x02);
    put(&mut cmos, 0x0b, 0x06, 0);
    assert_eq!(get(&mut cmos, 0x0b, 0), 0x02, "BCD stays");
    assert_eq!(get(&mut cmos, 0x0c, 0), 0);
    assert_eq!(get(&mut cmos, 0x0d, 0), 0x80);
    assert_eq!(cmos.read(0, 0), 0xff);
    for index in (0x0e..0x80).filter(|&i| i != 0x32) {
        put(&mut cmos, index, index ^ 0x5a, 0);
    }
    for index in (0x0e..0x80).filter(|&i| i != 0x32) {
        // With the top bit of the index, which is the switch for NMI.
        assert_eq!(get(&mut cmos, index | 0x80, 0), index ^ 0x5a);
    }
}

#[test]
fn the_power_button_and_its_interrupt() {
    let mut power = Power::new();
    power.press();
    assert!(!power.line(), "not enabled");
    assert_eq!(power.read(power::STATUS, 2, 0), 0x100);
    power.write(power::ENABLE, 2, 0x100, 0);
    assert!(power.line());
    assert_eq!(power.read(power::STATUS, 4, 0), 0x0100_0100);
    power.write(power::STATUS, 2, 0x0001, 0);
    assert!(power.line());
    power.write(power::STATUS + 1, 1, 0x01, 0);
    assert!(!power.line());
    assert_eq!(power.read(power::STATUS, 2, 0), 0);
}

#[test]
fn off_and_reset() {
    let mut power = Power::new();
    assert_eq!(power.read(power::CONTROL, 2, 0), 1, "SCI_EN");
    // ACPI writes the type first, then the type with the enable.
    let typed = u32::from(power::S5) << 10;
    power.write(power::CONTROL, 2, typed, 0);
    assert_eq!(power.request(), None);
    power.write(power::CONTROL, 2, 1 << 13, 0);
    assert_eq!(power.request(), None, "another type");
    power.write(power::CONTROL, 2, typed | 1 << 13, 0);
    assert_eq!(power.request(), Some(Request::Off));
    assert_eq!(power.read(power::CONTROL, 2, 0), typed | 1);

    let mut power = Power::new();
    power.write(power::RESET, 1, 0, 0);
    assert_eq!(power.request(), None);
    power.write(power::RESET, 1, power::RESET_VALUE.into(), 0);
    assert_eq!(power.request(), Some(Request::Reset));
}

#[test]
fn the_pm_timer() {
    let mut power = Power::new();
    assert_eq!(power.read(power::TIMER, 4, 0), 0);
    assert_eq!(power.read(power::TIMER, 4, SECOND), 3_579_545);
    assert_eq!(power.read(power::TIMER + 1, 1, SECOND), 3_579_545 >> 8 & 0xff);
    let late = u64::MAX;
    let ticks = u128::from(late) * 3_579_545 / 1_000_000_000;
    assert_eq!(power.read(power::TIMER, 4, late), ticks as u32);
}
