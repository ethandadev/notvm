//! TPM 2.0 behind the PC Client "Command Response Buffer" register window (one locality).
//!
//! The registers are ours; the commands are carried out by an [`Engine`], libtpms in a running VM. A command runs
//! on the vCPU that starts it, which is what a firmware TPM does to a real processor too.
pub mod libtpms;

use notvm_core::bus::Device;
use notvm_core::state::{damaged, Reader, Writer};

pub const SIZE: u64 = 0x1000;

const LOC_STATE: u64 = 0x00;
const LOC_CTRL: u64 = 0x08;
const LOC_STS: u64 = 0x0c;
const INTF_ID: u64 = 0x30;
const CTRL_REQ: u64 = 0x40;
const CTRL_STS: u64 = 0x44;
const CTRL_START: u64 = 0x4c;
const CTRL_CMD_SIZE: u64 = 0x58;
const CTRL_CMD_LADDR: u64 = 0x5c;
const CTRL_CMD_HADDR: u64 = 0x60;
const CTRL_RSP_SIZE: u64 = 0x64;
const CTRL_RSP_ADDR: u64 = 0x68;
const DATA: u64 = 0x80;
const BUFFER: usize = (SIZE - DATA) as usize;

/// Interface type CRB, CRB version 1, 64-byte transfers, CRB capable and selected; STMicroelectronics.
const INTERFACE_ID: u64 = (0x0001 << 48) | (0x104a << 32) | (1 << 17) | (1 << 14) | (3 << 11) | (1 << 4) | 1;

/// Something that executes TPM 2.0 commands.
pub trait Engine: Send {
    fn process(&mut self, command: &[u8]) -> Vec<u8>;

    /// What the engine holds only while it is powered: sessions, the measurements in its registers, loaded keys.
    fn save(&mut self) -> Result<Vec<u8>, String> {
        Err("this TPM cannot be suspended".into())
    }
    /// Carry on from what [`Engine::save`] returned.
    fn restore(&mut self, _state: &[u8]) -> Result<(), String> {
        Err("this TPM cannot be suspended".into())
    }
}

pub struct Tpm {
    /// Guest physical address of the register window, which the guest reads back as buffer addresses.
    base: u64,
    engine: Box<dyn Engine>,
    granted: bool,
    idle: bool,
    buffer: [u8; BUFFER],
}

impl Tpm {
    pub fn new(base: u64, engine: Box<dyn Engine>) -> Tpm {
        Tpm { base, engine, granted: false, idle: true, buffer: [0; BUFFER] }
    }

    fn run(&mut self) {
        // A command carries its own length, after a two-byte tag.
        let len = u32::from_be_bytes(self.buffer[2..6].try_into().unwrap()) as usize;
        let command = self.buffer[..len.clamp(10, BUFFER)].to_vec();
        let mut response = self.engine.process(&command);
        if command.starts_with(&[0x80, 0x01]) {
            identity::rewrite(&command, &mut response);
        }
        let n = response.len().min(BUFFER);
        self.buffer[..n].copy_from_slice(&response[..n]);
    }

    fn register(&self, off: u64) -> u32 {
        let buffer = self.base + DATA;
        match off {
            // Register contents are valid, and locality 0 is assigned once asked for.
            LOC_STATE => (1 << 7) | ((self.granted as u32) << 1) | 1,
            LOC_STS => self.granted as u32,
            o if o == INTF_ID => INTERFACE_ID as u32,
            o if o == INTF_ID + 4 => (INTERFACE_ID >> 32) as u32,
            CTRL_STS => (self.idle as u32) << 1,
            CTRL_CMD_SIZE | CTRL_RSP_SIZE => BUFFER as u32,
            CTRL_CMD_LADDR | CTRL_RSP_ADDR => buffer as u32,
            CTRL_CMD_HADDR => (buffer >> 32) as u32,
            o if o == CTRL_RSP_ADDR + 4 => (buffer >> 32) as u32,
            _ => 0,
        }
    }
}

impl Device for Tpm {
    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        w.bool(self.granted);
        w.bool(self.idle);
        w.bytes(&self.buffer);
        w.bytes(&self.engine.save()?);
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        (self.granted, self.idle) = (r.bool()?, r.bool()?);
        self.buffer = r.bytes()?.try_into().map_err(|_| damaged())?;
        self.engine.restore(r.bytes()?)
    }

    fn read(&mut self, off: u64, size: usize) -> u64 {
        if off >= DATA {
            let at = (off - DATA) as usize;
            let mut v = [0u8; 8];
            for (i, b) in v[..size].iter_mut().enumerate() {
                *b = *self.buffer.get(at + i).unwrap_or(&0);
            }
            return u64::from_le_bytes(v);
        }
        let aligned = off & !3;
        let mut v = self.register(aligned) as u64;
        if size == 8 {
            v |= (self.register(aligned + 4) as u64) << 32;
        }
        v >> ((off & 3) * 8)
    }

    fn write(&mut self, off: u64, size: usize, value: u64) {
        if off >= DATA {
            let at = (off - DATA) as usize;
            for (i, b) in value.to_le_bytes()[..size].iter().enumerate() {
                if let Some(slot) = self.buffer.get_mut(at + i) {
                    *slot = *b;
                }
            }
            return;
        }
        match off {
            LOC_CTRL if value & 1 != 0 => self.granted = true,
            LOC_CTRL if value & 2 != 0 => self.granted = false,
            // cmdReady and goIdle take effect at once.
            CTRL_REQ if value & 1 != 0 => self.idle = false,
            CTRL_REQ if value & 2 != 0 => self.idle = true,
            CTRL_START if value & 1 != 0 && self.granted => self.run(),
            _ => {}
        }
    }
}

/// libtpms says it is a software TPM made by IBM; a laptop has one from a chip maker.
mod identity {
    const GET_CAPABILITY: u32 = 0x17a;
    const TPM_PROPERTIES: u32 = 6;

    fn replacement(property: u32) -> Option<u32> {
        let text = |t: &[u8; 4]| Some(u32::from_be_bytes(*t));
        match property {
            0x105 => text(b"STM "),
            0x106 => text(b"ST33"),
            0x107 => text(b"HTPH"),
            0x108 => text(b"AHD8"),
            0x109 => Some(0),
            0x10b => Some(0x0001_0101),
            0x10c => Some(0),
            _ => None,
        }
    }

    /// Edit the answer to `TPM2_GetCapability(TPM_CAP_TPM_PROPERTIES)` in place. Only for commands without
    /// sessions: with them the response is authenticated and must not change.
    pub fn rewrite(command: &[u8], response: &mut [u8]) {
        let word = |b: &[u8], at: usize| b.get(at..at + 4).map(|w| u32::from_be_bytes(w.try_into().unwrap()));
        // Header (tag, size, code), then for the response: moreData, capability, count, (property, value)...
        if word(command, 6) != Some(GET_CAPABILITY) || word(response, 6) != Some(0) {
            return;
        }
        if word(response, 11) != Some(TPM_PROPERTIES) {
            return;
        }
        let count = word(response, 15).unwrap_or(0) as usize;
        for entry in response.get_mut(19..).unwrap_or_default().as_chunks_mut::<8>().0.iter_mut().take(count) {
            if let Some(v) = replacement(u32::from_be_bytes(entry[..4].try_into().unwrap())) {
                entry[4..].copy_from_slice(&v.to_be_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        struct Keeps;
        impl Engine for Keeps {
            fn process(&mut self, _command: &[u8]) -> Vec<u8> {
                Vec::new()
            }
            fn save(&mut self) -> Result<Vec<u8>, String> {
                Ok(vec![1, 2, 3])
            }
        }
        let mut tpm = Tpm::new(BASE, Box::new(Keeps));
        (tpm.granted, tpm.idle) = (true, false);
        tpm.buffer.iter_mut().enumerate().for_each(|(i, v)| *v = i as u8);
        let mut w = Writer::default();
        tpm.save(&mut w).unwrap();
        // What the engine holds is the library's own.
        crate::pci::saved::pinned("the TPM", &w.0, (3989, 0x4d4d_fb62_c299_05f6));
    }

    const BASE: u64 = 0x9004_0000;

    struct Fixed(Vec<u8>);

    impl Engine for Fixed {
        fn process(&mut self, _command: &[u8]) -> Vec<u8> {
            self.0.clone()
        }
    }

    fn command(code: u32) -> Vec<u8> {
        let mut c = vec![0x80, 0x01, 0, 0, 0, 12];
        c.extend_from_slice(&code.to_be_bytes());
        c.extend_from_slice(&[0, 0]);
        c
    }

    /// The sequence a driver uses: locality, ready, write, start, read, idle.
    fn transact(tpm: &mut Tpm, command: &[u8], len: usize) -> Vec<u8> {
        tpm.write(LOC_CTRL, 4, 1);
        assert_eq!(tpm.read(LOC_STS, 4) & 1, 1);
        tpm.write(CTRL_REQ, 4, 1);
        assert_eq!((tpm.read(CTRL_REQ, 4), tpm.read(CTRL_STS, 4)), (0, 0));
        for (i, b) in command.iter().enumerate() {
            tpm.write(DATA + i as u64, 1, *b as u64);
        }
        tpm.write(CTRL_START, 4, 1);
        assert_eq!(tpm.read(CTRL_START, 4), 0);
        let response = (0..len).map(|i| tpm.read(DATA + i as u64, 1) as u8).collect();
        tpm.write(CTRL_REQ, 4, 2);
        assert_eq!(tpm.read(CTRL_STS, 4), 2);
        response
    }

    #[test]
    fn identifies_itself_as_crb() {
        let mut tpm = Tpm::new(BASE, Box::new(Fixed(Vec::new())));
        let id = tpm.read(INTF_ID, 4);
        assert_eq!((id & 0xf, (id >> 14) & 1), (1, 1));
        assert_eq!(tpm.read(CTRL_RSP_ADDR, 8), BASE + DATA);
        assert_eq!(tpm.read(CTRL_CMD_SIZE, 4), BUFFER as u64);
    }

    #[test]
    fn carries_a_command_to_the_engine_and_back() {
        let response = vec![0x80, 0x01, 0, 0, 0, 10, 0, 0, 0, 0];
        let mut tpm = Tpm::new(BASE, Box::new(Fixed(response.clone())));
        assert_eq!(transact(&mut tpm, &command(0x144), 10), response);
    }

    #[test]
    fn the_manufacturer_is_not_a_software_tpm() {
        let mut response = vec![0x80, 0x01, 0, 0, 0, 27, 0, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0, 0, 1];
        response.extend_from_slice(&0x105u32.to_be_bytes());
        response.extend_from_slice(b"IBM ");
        let mut tpm = Tpm::new(BASE, Box::new(Fixed(response)));
        assert_eq!(&transact(&mut tpm, &command(0x17a), 27)[23..], b"STM ");
    }

    #[test]
    fn a_hostile_length_and_offset_stay_inside_the_buffer() {
        let mut tpm = Tpm::new(BASE, Box::new(Fixed(vec![1; BUFFER + 100])));
        tpm.write(LOC_CTRL, 4, 1);
        tpm.write(DATA + 2, 4, 0xffff_ffff);
        tpm.write(CTRL_START, 4, 1);
        tpm.write(SIZE - 1, 8, u64::MAX);
        assert_eq!(tpm.read(SIZE - 1, 8), 0xff);
    }

    /// An engine that answers anything with anything, often a properties list for the identity to be put in.
    struct Babbling(crate::fuzz::Rng);

    impl Engine for Babbling {
        fn process(&mut self, _command: &[u8]) -> Vec<u8> {
            let rng = &mut self.0;
            let n = rng.below(BUFFER as u64 + 64) as usize;
            let mut response = rng.bytes(n);
            if response.len() >= 19 && rng.below(2) == 0 {
                response[6..10].fill(0);
                response[11..15].copy_from_slice(&6u32.to_be_bytes());
                let count = if rng.below(4) == 0 { rng.value() } else { rng.below(8) };
                response[15..19].copy_from_slice(&(count as u32).to_be_bytes());
                for entry in response[19..].as_chunks_mut::<8>().0 {
                    entry[..4].copy_from_slice(&(0x100 + rng.below(16) as u32).to_be_bytes());
                }
            }
            response
        }
    }

    #[test]
    fn survives_anything_the_guest_does() {
        use crate::fuzz::Rng;
        for seed in 0..300 {
            let mut rng = Rng::new(seed);
            let mut tpm = Tpm::new(BASE, Box::new(Babbling(Rng::new(!seed))));
            for _ in 0..300 {
                let size = 1 << rng.below(4);
                let at = match rng.below(4) {
                    0 => rng.below(SIZE + 16),
                    1 => SIZE - rng.below(16),
                    _ => rng.below(DATA + 16) & !3,
                };
                match rng.below(5) {
                    0 => {
                        tpm.read(at, size);
                    }
                    1 => {
                        // A command, mostly a GetCapability, with a length that may be anything.
                        let mut c = command(if rng.below(2) == 0 { 0x17a } else { rng.next() as u32 });
                        c[2..6].copy_from_slice(&(rng.value() as u32).to_be_bytes());
                        for (i, b) in c.iter().enumerate() {
                            tpm.write(DATA + i as u64, 1, *b as u64);
                        }
                        tpm.write(LOC_CTRL, 4, rng.below(4));
                        tpm.write(CTRL_START, 4, rng.below(2));
                    }
                    _ => tpm.write(at, size, rng.value()),
                }
            }
        }
    }
}
