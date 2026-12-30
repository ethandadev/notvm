//! ARM PrimeCell PL011 UART (console).
use notvm_core::bus::Device;
use notvm_core::state::{Reader, Writer};
use notvm_hv::Gic;
use std::collections::VecDeque;
use std::io::Write;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};

const DR: u64 = 0x00;
const FR: u64 = 0x18;
const IMSC: u64 = 0x38;
const RIS: u64 = 0x3c;
const MIS: u64 = 0x40;
const ICR: u64 = 0x44;

const INT_RX: u32 = 1 << 4;
const INT_TX: u32 = 1 << 5;
/// The most kept that the guest has not read: a line may send for ever to a guest that is not listening.
const UNREAD: usize = 64 << 10;

/// The programs attached to the console through a socket.
pub type Clients = Arc<Mutex<Vec<Arc<UnixStream>>>>;

pub struct Pl011 {
    intid: u32,
    rx: VecDeque<u8>,
    imsc: u32,
    tx_ris: bool,
    regs: [u32; 0x400 / 4],
    out: Vec<u8>,
    /// The machine is being saved: what is typed now is dropped.
    frozen: bool,
    /// Programs attached to the console through a socket, which see what it prints.
    clients: Option<Clients>,
    /// A serial device of the Mac's, which what it prints goes out on too.
    line: Option<SyncSender<Vec<u8>>>,
}

impl Pl011 {
    pub fn new(intid: u32) -> Pl011 {
        Pl011 {
            intid,
            rx: VecDeque::new(),
            imsc: 0,
            tx_ris: true,
            regs: [0; 0x400 / 4],
            out: Vec::with_capacity(4096),
            frozen: false,
            clients: None,
            line: None,
        }
    }

    /// Show what the console prints to these programs too.
    pub fn share(&mut self, clients: Clients) {
        self.clients = Some(clients);
    }

    /// Send what the console prints out on a serial line too.
    pub fn share_line(&mut self, line: SyncSender<Vec<u8>>) {
        self.line = Some(line);
    }

    fn ris(&self) -> u32 {
        (if self.rx.is_empty() { 0 } else { INT_RX }) | (if self.tx_ris { INT_TX } else { 0 })
    }

    fn update_irq(&self) {
        Gic::set_spi(self.intid, self.ris() & self.imsc != 0);
    }

    /// Write buffered guest output to the host terminal.
    pub fn flush(&mut self) {
        if !self.out.is_empty() {
            let mut o = std::io::stdout().lock();
            let _ = o.write_all(&self.out);
            let _ = o.flush();
            if let Some(clients) = &self.clients {
                // One that has gone away, or is too slow to keep up, is let go: closed, so that what reads from it
                // ends too.
                clients.lock().unwrap().retain(|client| {
                    let written = (&**client).write_all(&self.out).is_ok();
                    if !written {
                        let _ = client.shutdown(Shutdown::Both);
                    }
                    written
                });
            }
            if let Some(line) = &self.line {
                // Dropped if the line is too far behind: the guest is not held up for it.
                let _ = line.try_send(self.out.clone());
            }
            self.out.clear();
        }
    }

    /// Feed a byte from the host terminal into the receive FIFO.
    pub fn push_rx(&mut self, b: u8) {
        if self.frozen || self.rx.len() >= UNREAD {
            return;
        }
        self.rx.push_back(b);
        self.update_irq();
    }
}

impl Device for Pl011 {
    fn read(&mut self, off: u64, _size: usize) -> u64 {
        match off {
            DR => {
                let v = self.rx.pop_front().unwrap_or(0);
                self.update_irq();
                v as u64
            }
            // TXFE (bit 7) always set; RXFE (bit 4) when the FIFO is empty.
            FR => (1 << 7) | if self.rx.is_empty() { 1 << 4 } else { 0 },
            IMSC => self.imsc as u64,
            RIS => self.ris() as u64,
            MIS => (self.ris() & self.imsc) as u64,
            // PrimeCell peripheral and cell IDs (identify a PL011 r1p5).
            0xfe0 => 0x11,
            0xfe4 => 0x10,
            0xfe8 => 0x34,
            0xfec => 0x00,
            0xff0 => 0x0d,
            0xff4 => 0xf0,
            0xff8 => 0x05,
            0xffc => 0xb1,
            o => self.regs.get((o / 4) as usize).copied().unwrap_or(0) as u64,
        }
    }

    fn freeze(&mut self) {
        self.frozen = true;
    }

    fn thaw(&mut self) {
        self.frozen = false;
    }

    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        self.flush();
        w.bytes(&self.rx.iter().copied().collect::<Vec<_>>());
        w.u32(self.imsc);
        w.bool(self.tx_ris);
        self.regs.iter().for_each(|&r| w.u32(r));
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        self.rx = r.bytes()?.iter().copied().collect();
        self.imsc = r.u32()?;
        self.tx_ris = r.bool()?;
        for reg in &mut self.regs {
            *reg = r.u32()?;
        }
        Ok(())
    }

    fn write(&mut self, off: u64, _size: usize, val: u64) {
        match off {
            DR => {
                notvm_core::timing::mark_first_output();
                self.out.push(val as u8);
                // Flush on newline or a full buffer; a background thread flushes partial lines (prompts).
                if val as u8 == b'\n' || self.out.len() >= 4096 {
                    self.flush();
                }
                self.tx_ris = true;
                self.update_irq();
            }
            IMSC => {
                self.imsc = val as u32;
                self.update_irq();
            }
            ICR => {
                if val as u32 & INT_TX != 0 {
                    self.tx_ris = false;
                }
                self.update_irq();
            }
            o => {
                if let Some(r) = self.regs.get_mut((o / 4) as usize) {
                    *r = val as u32;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        let mut port = Pl011::new(33);
        (port.rx, port.imsc, port.tx_ris) = ([1, 2, 3].into(), 4, true);
        port.regs.iter_mut().zip(5..).for_each(|(v, n)| *v = n);
        let mut w = Writer::default();
        port.save(&mut w).unwrap();
        crate::pci::saved::pinned("the serial port", &w.0, (1040, 0x9c67_6a35_5bf8_82c6));
    }
}
