//! The 16550A serial port, as far as a driver sees it: eight registers, the FIFOs, loopback and the
//! interrupts. Sending takes no time, and there is no clock here, so data below the receive trigger
//! level counts as a character timeout at once.

use std::collections::VecDeque;

/// Registers 0 and 1 are the divisor latch while this is set in the line control register.
const DLAB: u8 = 0x80;

// Interrupt enable.
const IER_RECEIVED: u8 = 1 << 0;
const IER_EMPTY: u8 = 1 << 1;
const IER_LINE: u8 = 1 << 2;
const IER_MODEM: u8 = 1 << 3;

// Interrupt identification.
const IIR_NONE: u8 = 0x01;
const IIR_LINE: u8 = 0x06;
const IIR_RECEIVED: u8 = 0x04;
const IIR_TIMEOUT: u8 = 0x0c;
const IIR_EMPTY: u8 = 0x02;
const IIR_MODEM: u8 = 0x00;
const IIR_FIFOS: u8 = 0xc0;

// FIFO control.
const FCR_ENABLE: u8 = 1 << 0;
const FCR_CLEAR_RECEIVE: u8 = 1 << 1;

const MCR_LOOP: u8 = 1 << 4;

const LSR_READY: u8 = 1 << 0;
const LSR_OVERRUN: u8 = 1 << 1;
/// The holding register and the shift register are empty.
const LSR_EMPTY: u8 = 0x60;

/// Clear to send, data set ready and carrier detect: a terminal is there.
const MSR_CONNECTED: u8 = 0xb0;

const FIFO: usize = 16;

#[derive(Debug)]
pub struct Uart {
    ier: u8,
    lcr: u8,
    mcr: u8,
    scratch: u8,
    divisor: [u8; 2],
    fifos: bool,
    trigger: usize,
    received: VecDeque<u8>,
    overrun: bool,
    /// The holding register has emptied and nobody has been told yet.
    emptied: bool,
    /// The modem lines that changed since the status was last read.
    changed: u8,
    sent: Vec<u8>,
}

impl Default for Uart {
    fn default() -> Uart {
        Uart {
            ier: 0,
            lcr: 0,
            mcr: 0,
            scratch: 0,
            // As firmware leaves it, at 115200 baud: this PC has none, and Linux divides by the latch
            // when its console is given without a speed.
            divisor: [1, 0],
            fifos: false,
            trigger: 1,
            received: VecDeque::new(),
            overrun: false,
            emptied: false,
            changed: 0,
            sent: Vec::new(),
        }
    }
}

impl Uart {
    pub fn new() -> Uart {
        Uart::default()
    }

    /// Register 0 to 7.
    pub fn read(&mut self, register: u8) -> u8 {
        let latch = self.lcr & DLAB != 0;
        match register & 7 {
            0 if latch => self.divisor[0],
            0 => self.received.pop_front().unwrap_or(0),
            1 if latch => self.divisor[1],
            1 => self.ier,
            2 => {
                let cause = self.cause();
                // Being told is what ends this one.
                if cause == IIR_EMPTY {
                    self.emptied = false;
                }
                cause | if self.fifos { IIR_FIFOS } else { 0 }
            }
            3 => self.lcr,
            4 => self.mcr,
            5 => {
                let ready = if self.received.is_empty() { 0 } else { LSR_READY };
                let overrun = if std::mem::take(&mut self.overrun) { LSR_OVERRUN } else { 0 };
                LSR_EMPTY | ready | overrun
            }
            6 => self.modem() | std::mem::take(&mut self.changed),
            _ => self.scratch,
        }
    }

    pub fn write(&mut self, register: u8, value: u8) {
        let latch = self.lcr & DLAB != 0;
        match register & 7 {
            0 if latch => self.divisor[0] = value,
            0 => self.send(value),
            1 if latch => self.divisor[1] = value,
            1 => {
                if value & !self.ier & IER_EMPTY != 0 {
                    self.emptied = true;
                }
                self.ier = value & 0x0f;
            }
            2 => self.control_fifos(value),
            3 => self.lcr = value,
            4 => self.control_modem(value),
            // The line and modem status are read-only.
            5 | 6 => {}
            _ => self.scratch = value,
        }
    }

    /// Whether the interrupt line is up.
    pub fn line(&self) -> bool {
        self.cause() != IIR_NONE
    }

    /// A byte from outside; false if there is no room for it now.
    pub fn receive(&mut self, byte: u8) -> bool {
        // In loopback the receiver hears only the transmitter.
        let room = self.mcr & MCR_LOOP == 0 && self.received.len() < self.capacity();
        if room {
            self.received.push_back(byte);
        }
        room
    }

    /// What was sent since the last call.
    pub fn take_sent(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.sent)
    }

    fn capacity(&self) -> usize {
        if self.fifos {
            FIFO
        } else {
            1
        }
    }

    /// The interrupt that the identification register names: the first of these that is both enabled
    /// and wanted.
    fn cause(&self) -> u8 {
        let on = |bit: u8| self.ier & bit != 0;
        if on(IER_LINE) && self.overrun {
            IIR_LINE
        } else if on(IER_RECEIVED) && !self.received.is_empty() {
            if self.fifos && self.received.len() < self.trigger {
                IIR_TIMEOUT
            } else {
                IIR_RECEIVED
            }
        } else if on(IER_EMPTY) && self.emptied {
            IIR_EMPTY
        } else if on(IER_MODEM) && self.changed != 0 {
            IIR_MODEM
        } else {
            IIR_NONE
        }
    }

    fn send(&mut self, byte: u8) {
        if self.mcr & MCR_LOOP == 0 {
            self.sent.push(byte);
        } else if self.received.len() < self.capacity() {
            self.received.push_back(byte);
        } else {
            self.overrun = true;
            // Without a FIFO the new byte takes the old one's place; a full FIFO keeps what it has.
            if !self.fifos {
                self.received[0] = byte;
            }
        }
        // Gone at once.
        self.emptied = true;
    }

    fn control_fifos(&mut self, value: u8) {
        let on = value & FCR_ENABLE != 0;
        // Turning the FIFOs on or off empties them, and the other bits count only with them on.
        if on != self.fifos || on && value & FCR_CLEAR_RECEIVE != 0 {
            self.received.clear();
        }
        self.fifos = on;
        self.trigger = if on { [1, 4, 8, 14][usize::from(value >> 6)] } else { 1 };
    }

    fn control_modem(&mut self, value: u8) {
        let before = self.modem();
        self.mcr = value & 0x1f;
        let after = self.modem();
        let changed = before ^ after;
        // CTS, DSR and DCD say that they changed, RI only that it ended.
        self.changed |= (changed >> 4 & 0x0b) | ((changed & before) >> 4 & 0x04);
    }

    /// The modem lines, in the upper half of the modem status register.
    fn modem(&self) -> u8 {
        if self.mcr & MCR_LOOP == 0 {
            return MSR_CONNECTED;
        }
        // Looped back: DTR to DSR, RTS to CTS, OUT1 to RI, OUT2 to DCD.
        let bit = |from: u8, to: u8| (self.mcr >> from & 1) << to;
        bit(0, 5) | bit(1, 4) | bit(2, 6) | bit(3, 7)
    }
}
