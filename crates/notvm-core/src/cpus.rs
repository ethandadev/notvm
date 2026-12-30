//! The processors and interrupt controller of a suspended machine, as they go into the file.

use crate::state::{damaged, Reader, Writer};
use notvm_hv::state::CpuState;

/// What is needed for the processors to carry on where they were.
#[derive(Debug, PartialEq)]
pub struct Processors {
    /// One for each processor; `None` for one the guest has switched off.
    pub cpus: Vec<Option<CpuState>>,
    pub interrupts: Vec<u8>,
    /// What the guest's counter read when they stopped.
    pub counter: u64,
}

impl Processors {
    pub fn save(&self, w: &mut Writer) {
        w.u64(self.counter);
        w.bytes(&self.interrupts);
        w.u32(self.cpus.len() as u32);
        for cpu in &self.cpus {
            w.bool(cpu.is_some());
            let Some(cpu) = cpu else { continue };
            cpu.registers.iter().for_each(|&r| w.u64(r));
            cpu.vectors.iter().for_each(|v| v.iter().for_each(|&b| w.u8(b)));
            for list in [&cpu.system, &cpu.interrupt] {
                w.u32(list.len() as u32);
                for &(register, value) in list {
                    w.u16(register);
                    w.u64(value);
                }
            }
            w.bool(cpu.timer_masked);
        }
    }

    pub fn restore(r: &mut Reader) -> Result<Processors, String> {
        let counter = r.u64()?;
        let interrupts = r.bytes()?.to_vec();
        let count = r.u32()?;
        // More than any Mac has: a damaged number must not make us allocate without end.
        if count > 256 {
            return Err(damaged());
        }
        let cpus = (0..count)
            .map(|_| {
                if !r.bool()? {
                    return Ok(None);
                }
                let mut registers = [0; notvm_hv::state::REGISTERS];
                for value in &mut registers {
                    *value = r.u64()?;
                }
                let mut vectors = [[0; 16]; notvm_hv::state::VECTORS];
                for value in &mut vectors {
                    value.copy_from_slice(r.take(16)?);
                }
                let mut list = || {
                    let n = r.u32()?;
                    if n > 256 {
                        return Err(damaged());
                    }
                    (0..n).map(|_| Ok((r.u16()?, r.u64()?))).collect::<Result<Vec<_>, String>>()
                };
                let (system, interrupt) = (list()?, list()?);
                let timer_masked = r.bool()?;
                Ok(Some(CpuState { registers, vectors, system, interrupt, timer_masked }))
            })
            .collect::<Result<_, String>>()?;
        Ok(Processors { cpus, interrupts, counter })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processors_go_into_the_file_and_come_out_the_same() {
        let cpu = CpuState {
            registers: std::array::from_fn(|i| i as u64),
            vectors: std::array::from_fn(|i| [i as u8; 16]),
            system: vec![(0xc080, 1), (0xdf19, 2)],
            interrupt: vec![(0xc230, 0xf0)],
            timer_masked: true,
        };
        let saved = Processors { cpus: vec![Some(cpu), None], interrupts: vec![1, 2, 3], counter: 99 };
        let mut w = Writer::default();
        saved.save(&mut w);
        let mut r = Reader::new(&w.0);
        assert_eq!(Processors::restore(&mut r).unwrap(), saved);
        assert!(r.finish().is_ok());
        assert!(Processors::restore(&mut Reader::new(&w.0[..w.0.len() - 1])).is_err());
    }

    /// A change here needs a bit of its own in the number of the file: see `WRITTEN_BY_1_6` in notvm-cli's suspend.rs.
    #[test]
    fn what_is_saved_is_pinned() {
        let cpu = CpuState {
            registers: std::array::from_fn(|i| i as u64),
            vectors: std::array::from_fn(|i| [i as u8; 16]),
            system: vec![(1, 2)],
            interrupt: vec![(3, 4), (5, 6)],
            timer_masked: true,
        };
        let mut w = Writer::default();
        Processors { cpus: vec![Some(cpu), None], interrupts: vec![7, 8, 9], counter: 10 }.save(&mut w);
        let mut is = [&10u64.to_le_bytes()[..], &3u64.to_le_bytes(), &[7, 8, 9], &2u32.to_le_bytes(), &[1]].concat();
        is.extend((0..35u64).flat_map(u64::to_le_bytes));
        is.extend((0..32u8).flat_map(|v| [v; 16]));
        for list in [&[(1u16, 2u64)][..], &[(3, 4), (5, 6)]] {
            is.extend((list.len() as u32).to_le_bytes());
            for (register, value) in list {
                is.extend(register.to_le_bytes());
                is.extend(value.to_le_bytes());
            }
        }
        // The timer of the first is masked; the second is off.
        is.extend([1, 0]);
        assert!(w.0 == is);
    }
}
