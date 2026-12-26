//! NEON loads and stores of several registers or of one lane: LD1, ST1, LD1R. The register of the other
//! forms is loaded and stored with [`Asm::ldr_v`].

use super::*;

/// What happens to the base after the access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    Nothing,
    /// The number of bytes moved is added.
    Bytes,
    /// An X register is added.
    Reg(Reg),
}

impl After {
    fn field(self) -> u32 {
        match self {
            After::Nothing => 0,
            After::Bytes => 1 << 23 | 31 << 16,
            After::Reg(m) => 1 << 23 | u32::from(m.number()) << 16,
        }
    }
}

impl Asm {
    #[allow(clippy::too_many_arguments)]
    fn whole(&mut self, load: bool, arr: Arr, t: VReg, registers: u32, n: Base, after: After) -> Result {
        let opcode = match registers {
            1 => 7,
            2 => 10,
            3 => 6,
            4 => 2,
            _ => return Err(Error::Immediate),
        };
        let fields = arr.q() | (load as u32) << 22 | opcode << 12 | arr.size() << 10 | after.field();
        self.word(0x0c00_0000 | fields | n.field() << 5 | t.field());
        Ok(())
    }

    /// LD1 of 1 to 4 whole registers, `t` and those after it (V0 follows V31).
    pub fn ld1(&mut self, arr: Arr, t: VReg, registers: u32, n: impl Into<Base>, after: After) -> Result {
        self.whole(true, arr, t, registers, n.into(), after)
    }

    pub fn st1(&mut self, arr: Arr, t: VReg, registers: u32, n: impl Into<Base>, after: After) -> Result {
        self.whole(false, arr, t, registers, n.into(), after)
    }

    #[allow(clippy::too_many_arguments)]
    fn single(&mut self, load: bool, lane: Lane, t: VReg, index: u32, n: Base, after: After) -> Result {
        check(index < 16 >> lane.code(), Error::Immediate)?;
        // The lane number, in bytes, is spread over Q, S and size.
        let at = index << lane.code();
        let (opcode, size) = match lane {
            Lane::B => (0, at & 3),
            Lane::H => (2, at & 3),
            Lane::S => (4, 0),
            Lane::D => (4, 1),
        };
        let fields = (at >> 3) << 30 | (load as u32) << 22 | opcode << 13 | (at >> 2 & 1) << 12 | size << 10;
        self.word(0x0d00_0000 | fields | after.field() | n.field() << 5 | t.field());
        Ok(())
    }

    /// LD1 into one lane; the others stay.
    pub fn ld1_lane(&mut self, lane: Lane, t: VReg, index: u32, n: impl Into<Base>, after: After) -> Result {
        self.single(true, lane, t, index, n.into(), after)
    }

    pub fn st1_lane(&mut self, lane: Lane, t: VReg, index: u32, n: impl Into<Base>, after: After) -> Result {
        self.single(false, lane, t, index, n.into(), after)
    }

    /// LD1R: one value into every lane.
    pub fn ld1r(&mut self, arr: Arr, t: VReg, n: impl Into<Base>, after: After) {
        let fields = arr.q() | arr.size() << 10 | after.field();
        self.word(0x0d40_c000 | fields | n.into().field() << 5 | t.field());
    }
}
