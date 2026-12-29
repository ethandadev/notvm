//! What the processor reaches: physical memory with the chips in it, and the ports.

use std::sync::{Arc, Mutex};

use notvm_core::mem::GuestRam;
use notvm_x86::{Physical, Ports};

use crate::board::Board;
use crate::dma::Dma;
use crate::map;

const PAGE: usize = 4096;

/// RAM from 0, and the chips that have addresses.
///
/// The devices reach RAM by themselves, but only while the processor stands still: in an access to one of their
/// registers, or between two runs of the engine. What they wrote is in `dma`.
pub struct PcMemory {
    ram: Arc<GuestRam>,
    dma: Arc<Dma>,
    board: Arc<Mutex<Board>>,
    /// One bit for each page of RAM that code is kept from.
    watched: Vec<u64>,
    written: Vec<u64>,
}

impl PcMemory {
    /// `ram` starts at 0 and is whole pages up to [`map::RAM_MAX`]; `dma` is told by the devices on `board` of
    /// what they write to it.
    pub fn new(ram: Arc<GuestRam>, dma: Arc<Dma>, board: Arc<Mutex<Board>>) -> PcMemory {
        let size = ram.size;
        assert!(ram.base == 0 && size.is_multiple_of(PAGE) && size as u64 <= map::RAM_MAX, "{size} bytes of RAM");
        PcMemory { ram, dma, board, watched: vec![0; (size / PAGE).div_ceil(64)], written: Vec::new() }
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping lives as long as `self`. The processor writes to it through `&mut self` only, and the
        // devices while nobody holds a borrow of this: see the type.
        #[allow(unsafe_code)]
        unsafe {
            std::slice::from_raw_parts(self.ram.host_ptr(), self.ram.size)
        }
    }

    /// All of RAM, for filling it before the processor runs: writes here are not told to an engine.
    pub fn ram_mut(&mut self) -> &mut [u8] {
        // SAFETY: as in `bytes`, and `&mut self` keeps the processor's other accesses away.
        #[allow(unsafe_code)]
        unsafe {
            self.ram.bytes()
        }
    }

    /// The page was written: whoever keeps code from it has to hear.
    fn changed(&mut self, page: usize) {
        let bit = 1 << (page % 64);
        if self.watched.get(page / 64).is_some_and(|w| w & bit != 0) {
            self.watched[page / 64] &= !bit;
            self.written.push((page * PAGE) as u64);
        }
    }

    /// The bytes of an access, if all of it is RAM.
    fn range(&self, at: u64, size: u8) -> Option<std::ops::Range<usize>> {
        let from = usize::try_from(at).ok()?;
        let to = from.checked_add(size.into())?;
        (to <= self.ram.size).then_some(from..to)
    }
}

impl Physical for PcMemory {
    fn read(&mut self, at: u64, size: u8) -> u64 {
        if let Some(range) = self.range(at, size) {
            let mut v = [0; 8];
            v[..usize::from(size)].copy_from_slice(&self.bytes()[range]);
            return u64::from_le_bytes(v);
        }
        let value = if Board::holds(at) { self.board.lock().unwrap().read(at, size) } else { !0 };
        value & (!0 >> (64 - 8 * u32::from(size)))
    }

    fn write(&mut self, at: u64, size: u8, value: u64) {
        if let Some(range) = self.range(at, size) {
            let page = range.start / PAGE;
            self.ram_mut()[range].copy_from_slice(&value.to_le_bytes()[..usize::from(size)]);
            self.changed(page);
        } else if Board::holds(at) {
            self.board.lock().unwrap().write(at, size, value);
        }
    }

    fn ram(&self, at: u64) -> Option<&[u8; 4096]> {
        let page = usize::try_from(at).ok()? / PAGE;
        self.bytes().as_chunks().0.get(page)
    }

    fn host(&mut self, at: u64, write: bool) -> Option<*mut u8> {
        let page = usize::try_from(at).ok()? / PAGE;
        if page >= self.ram.size / PAGE || write && self.watched[page / 64] & 1 << (page % 64) != 0 {
            return None;
        }
        // Inside `ram`, which is never made longer or shorter, so the address stays.
        Some(self.ram.host_ptr().wrapping_add(page * PAGE))
    }

    fn watch(&mut self, at: u64) -> bool {
        let page = at as usize / PAGE;
        let known = at < self.ram.size as u64;
        if known {
            self.watched[page / 64] |= 1 << (page % 64);
        }
        known
    }

    fn written(&mut self) -> Option<u64> {
        if self.dma.any() {
            for page in self.dma.take() {
                self.changed(page as usize);
            }
        }
        self.written.pop()
    }
}

/// The ports, and the model-specific registers of the chips.
pub struct PcPorts(pub Arc<Mutex<Board>>);

impl Ports for PcPorts {
    fn input(&mut self, port: u16, size: u8) -> u32 {
        self.0.lock().unwrap().input(port, size)
    }

    fn output(&mut self, port: u16, size: u8, value: u32) {
        self.0.lock().unwrap().output(port, size, value);
    }

    fn read_msr(&mut self, tsc: u64, number: u32) -> Option<u64> {
        self.0.lock().unwrap().read_msr(tsc, number)
    }

    fn write_msr(&mut self, tsc: u64, number: u32, value: u64) -> bool {
        self.0.lock().unwrap().write_msr(tsc, number, value)
    }

    fn read_cr8(&mut self) -> Option<u64> {
        Some((self.0.lock().unwrap().lapic.priority() >> 4).into())
    }

    fn write_cr8(&mut self, value: u64) {
        let mut board = self.0.lock().unwrap();
        board.lapic.set_priority((value as u8) << 4);
        board.settle();
    }
}
