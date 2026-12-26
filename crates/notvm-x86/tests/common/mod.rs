//! What the tests of the system side share: flat memory that stands in for paging where nothing is
//! mapped.

#![allow(dead_code)]

use notvm_x86::{Access, Cpu, Fault, Memory};

/// RAM from address 0; past it every page is absent.
pub struct Ram(pub Vec<u8>);

impl Ram {
    fn at(&mut self, cpu: &Cpu, at: u64, size: u8, why: Access) -> Result<&mut [u8], Fault> {
        // The error code a page walk would give for a page that is not there.
        let write = matches!(why, Access::Write | Access::SystemWrite | Access::ReadForWrite);
        let user = !matches!(why, Access::SystemRead | Access::SystemWrite) && cpu.cpl() == 3;
        let fault = Fault::Pf { addr: at, code: u32::from(write) << 1 | u32::from(user) << 2 };
        let from = usize::try_from(at).map_err(|_| fault)?;
        self.0.get_mut(from..from.saturating_add(size.into())).ok_or(fault)
    }

    pub fn put(&mut self, at: usize, bytes: &[u8]) {
        self.0[at..at + bytes.len()].copy_from_slice(bytes);
    }

    pub fn get(&self, at: u64, size: u8) -> u64 {
        let mut v = [0; 8];
        v[..usize::from(size)].copy_from_slice(&self.0[at as usize..at as usize + usize::from(size)]);
        u64::from_le_bytes(v)
    }
}

impl Memory for Ram {
    fn read(&mut self, cpu: &mut Cpu, at: u64, size: u8, why: Access) -> Result<u64, Fault> {
        let mut v = [0; 8];
        v[..usize::from(size)].copy_from_slice(self.at(cpu, at, size, why)?);
        Ok(u64::from_le_bytes(v))
    }

    fn write(&mut self, cpu: &mut Cpu, at: u64, size: u8, value: u64, why: Access) -> Result<(), Fault> {
        self.at(cpu, at, size, why)?.copy_from_slice(&value.to_le_bytes()[..usize::from(size)]);
        Ok(())
    }
}
