//! Branches, labels and the addresses of places in the code.

use super::*;

/// A place in the code of one [`Asm`], named before it is known.
///
/// Use it only with the [`Asm`] that made it: a label of another one is noticed only when this
/// one has made no label of the same number, and else stands for that label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Label(usize);

/// Where a branch goes: a label, or a number of bytes from the branch itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Label(Label),
    Rel(i64),
}

impl From<Label> for Target {
    fn from(label: Label) -> Target {
        Target::Label(label)
    }
}

/// The field an offset goes in.
#[derive(Clone, Copy, Debug)]
pub(super) enum Reach {
    /// B and BL: 128 MiB either way.
    Words26,
    /// B.cond, CBZ, CBNZ and the literal loads: 1 MiB.
    Words19,
    /// TBZ and TBNZ: 32 KiB.
    Words14,
    /// ADR: 1 MiB, to the byte.
    Bytes21,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Fixup {
    at: usize,
    label: Label,
    reach: Reach,
}

/// The bits an offset of so many bytes puts into an instruction.
fn offset_field(reach: Reach, offset: i64) -> Result<u32> {
    let words = |bits| {
        check(offset % 4 == 0, Error::Range)?;
        signed(offset / 4, bits).ok_or(Error::Range)
    };
    Ok(match reach {
        Reach::Words26 => words(26)?,
        Reach::Words19 => words(19)? << 5,
        Reach::Words14 => words(14)? << 5,
        Reach::Bytes21 => {
            let bytes = signed(offset, 21).ok_or(Error::Range)?;
            (bytes & 3) << 29 | (bytes >> 2) << 5
        }
    })
}

/// B or BL over `offset` bytes, for writing over an instruction that is already in the code cache.
pub fn branch_word(link: bool, offset: i64) -> Result<u32> {
    Ok(0x1400_0000 | (link as u32) << 31 | offset_field(Reach::Words26, offset)?)
}

impl Asm {
    pub fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() - 1)
    }

    /// Puts the label here.
    pub fn bind(&mut self, label: Label) -> Result {
        let here = self.words.len();
        match self.labels.get_mut(label.0) {
            Some(place @ None) => {
                *place = Some(here);
                Ok(())
            }
            _ => Err(Error::Label),
        }
    }

    pub(super) fn to(&mut self, word: u32, reach: Reach, target: Target) -> Result {
        match target {
            Target::Rel(offset) => self.word(word | offset_field(reach, offset)?),
            Target::Label(label) => {
                check(label.0 < self.labels.len(), Error::Label)?;
                self.fixups.push(Fixup { at: self.words.len(), label, reach });
                self.word(word);
            }
        }
        Ok(())
    }

    pub(super) fn join(&mut self) -> Result {
        for fixup in &self.fixups {
            let place = self.labels[fixup.label.0].ok_or(Error::Label)?;
            let offset = (place as i64 - fixup.at as i64) * 4;
            self.words[fixup.at] |= offset_field(fixup.reach, offset)?;
        }
        Ok(())
    }

    pub fn b(&mut self, to: impl Into<Target>) -> Result {
        self.to(0x1400_0000, Reach::Words26, to.into())
    }

    pub fn bl(&mut self, to: impl Into<Target>) -> Result {
        self.to(0x9400_0000, Reach::Words26, to.into())
    }

    pub fn b_cond(&mut self, cond: Cond, to: impl Into<Target>) -> Result {
        self.to(0x5400_0000 | cond.bits(), Reach::Words19, to.into())
    }

    pub fn cbz(&mut self, size: Size, t: impl RegZr, to: impl Into<Target>) -> Result {
        self.to(0x3400_0000 | size.sf() | t.field(), Reach::Words19, to.into())
    }

    pub fn cbnz(&mut self, size: Size, t: impl RegZr, to: impl Into<Target>) -> Result {
        self.to(0x3500_0000 | size.sf() | t.field(), Reach::Words19, to.into())
    }

    fn test_branch(&mut self, base: u32, t: u32, bit: u32, to: Target) -> Result {
        check(bit < 64, Error::Immediate)?;
        self.to(base | (bit >> 5) << 31 | (bit & 31) << 19 | t, Reach::Words14, to)
    }

    /// TBZ: branches if one bit, 0 to 63, is clear.
    pub fn tbz(&mut self, t: impl RegZr, bit: u32, to: impl Into<Target>) -> Result {
        self.test_branch(0x3600_0000, t.field(), bit, to.into())
    }

    pub fn tbnz(&mut self, t: impl RegZr, bit: u32, to: impl Into<Target>) -> Result {
        self.test_branch(0x3700_0000, t.field(), bit, to.into())
    }

    pub fn br(&mut self, n: impl RegZr) {
        self.word(0xd61f_0000 | n.field() << 5);
    }

    pub fn blr(&mut self, n: impl RegZr) {
        self.word(0xd63f_0000 | n.field() << 5);
    }

    /// RET, which the processor predicts as a return. Usually through [`X30`].
    pub fn ret(&mut self, n: impl RegZr) {
        self.word(0xd65f_0000 | n.field() << 5);
    }

    /// The address of a place up to 1 MiB away.
    pub fn adr(&mut self, d: impl RegZr, to: impl Into<Target>) -> Result {
        self.to(0x1000_0000 | d.field(), Reach::Bytes21, to.into())
    }

    /// ADRP: the address of the 4 KiB page `pages` pages from this instruction's own.
    pub fn adrp(&mut self, d: impl RegZr, pages: i64) -> Result {
        let field = signed(pages, 21).ok_or(Error::Range)?;
        self.word(0x9000_0000 | (field & 3) << 29 | (field >> 2) << 5 | d.field());
        Ok(())
    }
}
