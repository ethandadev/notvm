//! The 16550 serial port. So far it only sends.

/// Times are [`notvm_x86::Signals::time`] everywhere, in nanoseconds.
#[derive(Debug, Default)]
pub struct Uart {
    sent: Vec<u8>,
}

impl Uart {
    pub fn new() -> Uart {
        Uart::default()
    }

    /// Register 0 to 7.
    pub fn read(&mut self, register: u8) -> u8 {
        // The line status: ready to send.
        if register == 5 {
            0x60
        } else {
            0
        }
    }

    pub fn write(&mut self, register: u8, value: u8) {
        if register == 0 {
            self.sent.push(value);
        }
    }

    /// Whether the interrupt line is up.
    pub fn line(&self) -> bool {
        false
    }

    /// A byte from outside; false if there is no room for it now.
    pub fn receive(&mut self, _byte: u8) -> bool {
        false
    }

    /// What was sent since the last call.
    pub fn take_sent(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.sent)
    }
}
