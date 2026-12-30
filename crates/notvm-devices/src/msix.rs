//! MSI-X: the table of messages a PCI function sends instead of holding an interrupt line.
//!
//! A message is a single write, so an interrupt cannot stay raised while the driver is not looking, as a level
//! line can (see `irqline`).

/// What the function's capability says (see `PciConfig::msix_state`).
#[derive(Clone, Copy, Default)]
pub struct State {
    pub enabled: bool,
    pub masked: bool,
}

use notvm_core::state::{Reader, Writer, OTHER_DEVICES};

type Sender = Box<dyn Fn(u64, u32) + Send>;

#[derive(Clone, Copy)]
struct Entry {
    address: u64,
    data: u32,
    control: u32,
}

pub struct Msix {
    table: Vec<Entry>,
    /// Vectors raised while masked, sent when the mask is lifted.
    pending: u64,
    send: Sender,
}

impl Msix {
    /// `send` delivers the write of `data` to `address`. Every vector starts out masked.
    pub fn new(vectors: usize, send: impl Fn(u64, u32) + Send + 'static) -> Msix {
        assert!(vectors <= 64);
        Msix { table: vec![Entry { address: 0, data: 0, control: 1 }; vectors], pending: 0, send: Box::new(send) }
    }

    pub fn save(&self, w: &mut Writer) {
        w.u32(self.table.len() as u32);
        for e in &self.table {
            w.u64(e.address);
            w.u32(e.data);
            w.u32(e.control);
        }
        w.u64(self.pending);
    }

    pub fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        // A table of another length is another device's, which sits where this one does.
        if r.u32()? as usize != self.table.len() {
            return Err(OTHER_DEVICES.into());
        }
        for e in &mut self.table {
            (e.address, e.data, e.control) = (r.u64()?, r.u32()?, r.u32()?);
        }
        self.pending = r.u64()?;
        Ok(())
    }

    /// Size of the table in a BAR.
    pub fn table_size(&self) -> u64 {
        self.table.len() as u64 * 16
    }

    pub fn raise(&mut self, vector: usize, state: State) {
        if vector < self.table.len() {
            self.pending |= 1 << vector;
            self.flush(state);
        }
    }

    /// Send what is pending and no longer masked.
    pub fn flush(&mut self, state: State) {
        if !state.enabled || state.masked {
            return;
        }
        for (i, e) in self.table.iter().enumerate() {
            if self.pending & (1 << i) != 0 && e.control & 1 == 0 {
                self.pending &= !(1 << i);
                (self.send)(e.address, e.data);
            }
        }
    }

    /// Forget interrupts not yet sent (the function was reset). The table stays as the driver wrote it.
    pub fn clear(&mut self) {
        self.pending = 0;
    }

    fn dword(&self, off: u64) -> u32 {
        let Some(e) = self.table.get(off as usize / 16) else { return 0 };
        match off / 4 % 4 {
            0 => e.address as u32,
            1 => (e.address >> 32) as u32,
            2 => e.data,
            _ => e.control,
        }
    }

    /// Read the table at `off` bytes into it.
    pub fn read(&self, off: u64, size: usize) -> u64 {
        match size {
            8 => self.dword(off) as u64 | (self.dword(off.saturating_add(4)) as u64) << 32,
            4 => self.dword(off) as u64,
            _ => 0,
        }
    }

    /// Write the table at `off` bytes into it. Only whole, aligned words are accepted, as the specification asks.
    pub fn write(&mut self, off: u64, size: usize, value: u64, state: State) {
        if !matches!(size, 4 | 8) || !off.is_multiple_of(size as u64) {
            return;
        }
        for word in 0..size as u64 / 4 {
            let at = off + word * 4;
            let v = (value >> (32 * word)) as u32;
            let Some(e) = self.table.get_mut(at as usize / 16) else { return };
            match at / 4 % 4 {
                0 => e.address = e.address & !0xffff_ffff | v as u64,
                1 => e.address = e.address & 0xffff_ffff | (v as u64) << 32,
                2 => e.data = v,
                _ => e.control = v & 1,
            }
        }
        self.flush(state);
    }

    /// The pending bit array.
    pub fn pending(&self) -> u64 {
        self.pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn what_is_saved_is_pinned() {
        let mut m = Msix::new(2, |_, _| {});
        m.table = vec![Entry { address: 1, data: 2, control: 3 }, Entry { address: 4, data: 5, control: 6 }];
        m.pending = 7;
        let mut w = Writer::default();
        m.save(&mut w);
        crate::pci::saved::pinned("a table of messages", &w.0, (44, 0xe1f6_dcca_8613_bea7));
    }

    const ON: State = State { enabled: true, masked: false };

    /// Messages sent: (address, data).
    type Sent = Arc<Mutex<Vec<(u64, u32)>>>;

    #[test]
    fn a_table_of_another_length_is_another_device() {
        let mut w = Writer::default();
        Msix::new(3, |_, _| {}).save(&mut w);
        assert_eq!(Msix::new(2, |_, _| {}).restore(&mut Reader::new(&w.0)), Err(OTHER_DEVICES.to_string()));
    }

    fn recorded() -> (Msix, Sent) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let log = sent.clone();
        (Msix::new(2, move |a, d| log.lock().unwrap().push((a, d))), sent)
    }

    #[test]
    fn sends_the_written_message_each_time() {
        let (mut m, sent) = recorded();
        m.write(16, 8, 0x2_0400_0040, ON);
        m.write(24, 4, 129, ON);
        m.write(28, 4, 0, ON);
        assert_eq!(m.read(16, 8), 0x2_0400_0040);
        m.raise(1, ON);
        m.raise(1, ON);
        assert_eq!(*sent.lock().unwrap(), [(0x2_0400_0040, 129), (0x2_0400_0040, 129)]);
    }

    #[test]
    fn holds_a_masked_message_until_it_is_unmasked() {
        let (mut m, sent) = recorded();
        m.write(0, 4, 0x40, ON);
        m.write(8, 4, 128, ON);
        m.raise(0, ON); // the vector is still masked
        m.raise(0, State { enabled: true, masked: true });
        assert!(sent.lock().unwrap().is_empty());
        assert_eq!(m.pending(), 1);
        m.write(12, 4, 0, ON);
        assert_eq!(*sent.lock().unwrap(), [(0x40, 128)]);
        assert_eq!(m.pending(), 0);
    }

    #[test]
    fn survives_any_access() {
        let (mut m, _) = recorded();
        for off in [0, 1, 12, 28, 32, 1 << 20, u64::MAX - 8] {
            for size in [1, 2, 4, 8] {
                m.write(off, size, u64::MAX, ON);
                m.read(off, size);
            }
        }
        m.raise(usize::MAX, ON);
    }
}
