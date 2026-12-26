//! What the processor reaches: physical memory with the chips in it, and the ports.

use std::sync::{Arc, Mutex};

use notvm_x86::{Physical, Ports};

use crate::board::Board;
use crate::map;

const PAGE: usize = 4096;

/// RAM from 0, and the chips that have addresses.
pub struct PcMemory {
    ram: Vec<u8>,
    board: Arc<Mutex<Board>>,
    /// One bit for each page of RAM that code is kept from.
    watched: Vec<u64>,
    written: Vec<u64>,
}

impl PcMemory {
    /// `size` is in bytes, whole pages up to [`map::RAM_MAX`].
    pub fn new(size: usize, board: Arc<Mutex<Board>>) -> PcMemory {
        assert!(size.is_multiple_of(PAGE) && size as u64 <= map::RAM_MAX, "{size} bytes of RAM");
        PcMemory { ram: vec![0; size], board, watched: vec![0; (size / PAGE).div_ceil(64)], written: Vec::new() }
    }

    /// All of RAM, for filling it before the processor runs: writes here are not told to an engine.
    pub fn ram_mut(&mut self) -> &mut [u8] {
        &mut self.ram
    }

    /// The bytes of an access, if all of it is RAM.
    fn range(&self, at: u64, size: u8) -> Option<std::ops::Range<usize>> {
        let from = usize::try_from(at).ok()?;
        let to = from.checked_add(size.into())?;
        (to <= self.ram.len()).then_some(from..to)
    }
}

impl Physical for PcMemory {
    fn read(&mut self, at: u64, size: u8) -> u64 {
        if let Some(range) = self.range(at, size) {
            let mut v = [0; 8];
            v[..usize::from(size)].copy_from_slice(&self.ram[range]);
            return u64::from_le_bytes(v);
        }
        let value = if Board::holds(at) { self.board.lock().unwrap().read(at, size) } else { !0 };
        value & (!0 >> (64 - 8 * u32::from(size)))
    }

    fn write(&mut self, at: u64, size: u8, value: u64) {
        if let Some(range) = self.range(at, size) {
            let page = range.start / PAGE;
            self.ram[range].copy_from_slice(&value.to_le_bytes()[..usize::from(size)]);
            let bit = 1 << (page % 64);
            if self.watched[page / 64] & bit != 0 {
                self.watched[page / 64] &= !bit;
                self.written.push((page * PAGE) as u64);
            }
        } else if Board::holds(at) {
            self.board.lock().unwrap().write(at, size, value);
        }
    }

    fn ram(&self, at: u64) -> Option<&[u8; 4096]> {
        let page = usize::try_from(at).ok()? / PAGE;
        self.ram.as_chunks().0.get(page)
    }

    fn host(&mut self, at: u64, write: bool) -> Option<*mut u8> {
        let page = usize::try_from(at).ok()? / PAGE;
        if page >= self.ram.len() / PAGE || write && self.watched[page / 64] & 1 << (page % 64) != 0 {
            return None;
        }
        // Inside `ram`, which is never made longer or shorter, so the address stays.
        Some(self.ram.as_mut_ptr().wrapping_add(page * PAGE))
    }

    fn watch(&mut self, at: u64) -> bool {
        let page = at as usize / PAGE;
        let known = at < self.ram.len() as u64;
        if known {
            self.watched[page / 64] |= 1 << (page % 64);
        }
        known
    }

    fn written(&mut self) -> Option<u64> {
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
