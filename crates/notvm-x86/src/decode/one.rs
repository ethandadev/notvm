//! The one-byte opcode map.

use super::modrm::ModRm;
use super::{Decoder, Stop};
use crate::insn::{Op, Operand};
use crate::state::{Mode, CS, DS, ES, SS};

pub(super) const ALU: [Op; 8] = [Op::Add, Op::Or, Op::Adc, Op::Sbb, Op::And, Op::Sub, Op::Xor, Op::Cmp];
const SHIFT: [Op; 8] = [Op::Rol, Op::Ror, Op::Rcl, Op::Rcr, Op::Shl, Op::Shr, Op::Shl, Op::Sar];

impl Decoder<'_> {
    fn long(&self) -> bool {
        self.mode == Mode::Long64
    }

    /// Stack operations are 64-bit in 64-bit code unless 66 makes them 16-bit.
    pub(super) fn stack_size(&mut self) {
        if self.long() {
            self.out.opsize = if self.osize_prefix && self.rex & 8 == 0 { 2 } else { 8 };
        }
    }

    /// Near branches in 64-bit code are 64-bit whatever the prefixes say, as on Intel's processors.
    pub(super) fn branch_size(&mut self) {
        if self.long() {
            self.out.opsize = 8;
        }
    }

    /// The size of an "Iz" immediate or a relative displacement.
    fn z(&self) -> u8 {
        self.out.opsize.min(4)
    }

    fn imm_z(&mut self) -> Result<Operand, Stop> {
        Ok(Operand::Imm(self.signed(self.z())? as u64))
    }

    fn imm8(&mut self) -> Result<Operand, Stop> {
        Ok(Operand::Imm(self.number(1)?))
    }

    fn imm8_signed(&mut self) -> Result<Operand, Stop> {
        Ok(Operand::Imm(self.signed(1)? as u64))
    }

    pub(super) fn relative(&mut self, op: Op, size: u8) -> Result<(), Stop> {
        self.branch_size();
        let to = self.signed(size)?;
        self.set(op, Operand::Rel(to), Operand::None);
        Ok(())
    }

    /// An instruction of one register or memory operand.
    fn single(&mut self, op: Op, m: &ModRm, size: u8) {
        let a = self.rm(m, size);
        self.set(op, a, Operand::None);
    }

    fn string(&mut self, op: Op, byte: bool) {
        if byte {
            self.out.opsize = 1;
        }
        self.out.op = op;
    }
}

pub(super) fn decode(d: &mut Decoder, opcode: u8) -> Result<(), Stop> {
    // Where the low bit chooses between a byte and the full size.
    let size = if opcode & 1 == 0 { 1 } else { d.out.opsize };
    let acc = Operand::Reg { n: 0, size };
    let none = Operand::None;
    let long = d.long();
    match opcode {
        // ADD to CMP, six forms each.
        0x00..=0x3f if opcode & 7 < 6 => {
            d.out.opsize = size;
            let op = ALU[usize::from(opcode >> 3)];
            match opcode & 7 {
                0 | 1 => {
                    let m = d.modrm()?;
                    let (a, b) = (d.rm(&m, size), d.register(m.reg, size));
                    d.set(op, a, b);
                }
                2 | 3 => {
                    let m = d.modrm()?;
                    let (a, b) = (d.register(m.reg, size), d.rm(&m, size));
                    d.set(op, a, b);
                }
                4 => {
                    let b = d.imm8()?;
                    d.set(op, acc, b);
                }
                _ => {
                    let b = d.imm_z()?;
                    d.set(op, acc, b);
                }
            }
        }
        0x06 | 0x0e | 0x16 | 0x1e if !long => {
            let seg = [ES, CS, SS, DS][usize::from(opcode >> 3)];
            d.set(Op::Push, Operand::Seg(seg as u8), none);
        }
        0x07 | 0x17 | 0x1f if !long => {
            let seg = [ES, CS, SS, DS][usize::from(opcode >> 3)];
            d.set(Op::Pop, Operand::Seg(seg as u8), none);
        }
        0x27 | 0x2f | 0x37 | 0x3f if !long => super::system::adjust(d, opcode)?,
        0x40..=0x4f => {
            // Only outside 64-bit code, where these are REX prefixes.
            let a = Operand::Reg { n: opcode & 7, size: d.out.opsize };
            d.set(if opcode < 0x48 { Op::Inc } else { Op::Dec }, a, none);
        }
        0x50..=0x5f => {
            d.stack_size();
            let a = Operand::Reg { n: opcode & 7 | (d.rex & 1) << 3, size: d.out.opsize };
            d.set(if opcode < 0x58 { Op::Push } else { Op::Pop }, a, none);
        }
        0x60 if !long => d.out.op = Op::Pusha,
        0x61 if !long => d.out.op = Op::Popa,
        // BOUND, or an EVEX prefix.
        0x62 => {
            if long || d.peek()? >= 0xc0 {
                super::two::evex(d)?;
            } else {
                let m = d.modrm()?;
                if m.rm.is_memory() {
                    let size = d.out.opsize;
                    let (a, b) = (d.register(m.reg, size), d.rm(&m, size * 2));
                    d.set(Op::Bound, a, b);
                } else {
                    d.out.op = Op::Invalid;
                }
            }
        }
        0x63 => {
            let m = d.modrm()?;
            if long {
                let from = d.out.opsize.min(4);
                let (a, b) = (d.register(m.reg, d.out.opsize), d.rm(&m, from));
                d.set(Op::Movsxd, a, b);
            } else {
                super::system::arpl(d, &m);
            }
        }
        0x68 => {
            d.stack_size();
            let a = d.imm_z()?;
            d.set(Op::Push, a, none);
        }
        0x6a => {
            d.stack_size();
            let a = d.imm8_signed()?;
            d.set(Op::Push, a, none);
        }
        0x69 | 0x6b => {
            let m = d.modrm()?;
            let size = d.out.opsize;
            let (a, b) = (d.register(m.reg, size), d.rm(&m, size));
            let c = if opcode == 0x69 { d.imm_z()? } else { d.imm8_signed()? };
            d.out.op = Op::Imul;
            d.out.operands = [a, b, c];
        }
        0x6c | 0x6d => {
            d.out.opsize = size.min(4);
            d.string(Op::Ins, opcode == 0x6c);
        }
        0x6e | 0x6f => {
            d.out.opsize = size.min(4);
            d.string(Op::Outs, opcode == 0x6e);
        }
        0x70..=0x7f => {
            d.out.cc = opcode & 15;
            d.relative(Op::Jcc, 1)?;
        }
        0x80..=0x83 => {
            if opcode == 0x82 && long {
                return Ok(());
            }
            let size = if opcode == 0x80 || opcode == 0x82 { 1 } else { d.out.opsize };
            d.out.opsize = size;
            let m = d.modrm()?;
            let a = d.rm(&m, size);
            let b = match opcode {
                0x81 => d.imm_z()?,
                0x83 => d.imm8_signed()?,
                _ => d.imm8()?,
            };
            d.set(ALU[usize::from(m.group)], a, b);
        }
        0x84..=0x8b => {
            d.out.opsize = size;
            let m = d.modrm()?;
            let (rm, reg) = (d.rm(&m, size), d.register(m.reg, size));
            match opcode {
                0x84 | 0x85 => d.set(Op::Test, rm, reg),
                0x86 | 0x87 => d.set(Op::Xchg, rm, reg),
                0x88 | 0x89 => d.set(Op::Mov, rm, reg),
                _ => d.set(Op::Mov, reg, rm),
            }
        }
        0x8c | 0x8e => {
            let m = d.modrm()?;
            if m.group > 5 || (opcode == 0x8e && usize::from(m.group) == CS) {
                return Ok(());
            }
            let size = if m.rm.is_memory() || opcode == 0x8e { 2 } else { d.out.opsize };
            let (rm, seg) = (d.rm(&m, size), Operand::Seg(m.group));
            if opcode == 0x8c {
                d.set(Op::Mov, rm, seg);
            } else {
                d.set(Op::Mov, seg, rm);
            }
        }
        0x8d => {
            let m = d.modrm()?;
            if m.rm.is_memory() {
                let (a, b) = (d.register(m.reg, d.out.opsize), d.rm(&m, d.out.opsize));
                d.set(Op::Lea, a, b);
            }
        }
        0x8f => {
            // Other values of the reg field are AMD's XOP prefix.
            d.stack_size();
            let m = d.modrm()?;
            if m.group == 0 {
                d.single(Op::Pop, &m, d.out.opsize);
            }
        }
        // XCHG with the accumulator; 90 without REX.B is NOP or PAUSE.
        0x90..=0x97 => {
            let n = opcode & 7 | (d.rex & 1) << 3;
            if n == 0 {
                d.out.op = if d.out.rep == Some(0xf3) { Op::Pause } else { Op::Nop };
            } else {
                let size = d.out.opsize;
                d.set(Op::Xchg, Operand::Reg { n, size }, Operand::Reg { n: 0, size });
            }
        }
        0x98 => d.out.op = Op::Cbw,
        0x99 => d.out.op = Op::Cwd,
        0x9a | 0xea if !long => {
            let offset = d.number(d.z())? as u32;
            let selector = d.number(2)? as u16;
            d.set(if opcode == 0x9a { Op::CallFar } else { Op::JmpFar }, Operand::Far { selector, offset }, none);
        }
        0x9b => d.out.op = Op::Fwait,
        0x9c => {
            d.stack_size();
            d.out.op = Op::Pushf;
        }
        0x9d => {
            d.stack_size();
            d.out.op = Op::Popf;
        }
        0x9e => d.out.op = Op::Sahf,
        0x9f => d.out.op = Op::Lahf,
        0xa0..=0xa3 => {
            d.out.opsize = size;
            let offset = d.number(d.out.adsize)?;
            let memory = d.absolute(offset, size);
            if opcode < 0xa2 {
                d.set(Op::Mov, acc, memory);
            } else {
                d.set(Op::Mov, memory, acc);
            }
        }
        0xa4..=0xa7 | 0xaa..=0xaf => {
            let op = match opcode & !1 {
                0xa4 => Op::Movs,
                0xa6 => Op::Cmps,
                0xaa => Op::Stos,
                0xac => Op::Lods,
                _ => Op::Scas,
            };
            d.string(op, opcode & 1 == 0);
        }
        0xa8 | 0xa9 => {
            d.out.opsize = size;
            let b = if opcode == 0xa8 { d.imm8()? } else { d.imm_z()? };
            d.set(Op::Test, acc, b);
        }
        0xb0..=0xbf => {
            let size = if opcode < 0xb8 { 1 } else { d.out.opsize };
            d.out.opsize = size;
            let a = d.register(opcode & 7 | (d.rex & 1) << 3, size);
            let b = Operand::Imm(d.number(size)?);
            d.set(Op::Mov, a, b);
        }
        0xc0 | 0xc1 | 0xd0..=0xd3 => {
            d.out.opsize = size;
            let m = d.modrm()?;
            let a = d.rm(&m, size);
            let b = match opcode {
                0xc0 | 0xc1 => d.imm8()?,
                0xd0 | 0xd1 => Operand::Imm(1),
                _ => Operand::Reg { n: 1, size: 1 },
            };
            d.set(SHIFT[usize::from(m.group)], a, b);
        }
        0xc2 | 0xc3 => {
            d.branch_size();
            let pop = if opcode == 0xc2 { Operand::Imm(d.number(2)?) } else { none };
            d.set(Op::Ret, pop, none);
        }
        // LES and LDS, or a VEX prefix.
        0xc4 | 0xc5 => {
            if long || d.peek()? >= 0xc0 {
                super::two::vex(d, opcode)?;
            } else {
                let m = d.modrm()?;
                super::system::load_far(d, &m, if opcode == 0xc4 { Op::Les } else { Op::Lds });
            }
        }
        0xc6 | 0xc7 => {
            d.out.opsize = size;
            let m = d.modrm()?;
            if m.group == 0 {
                let a = d.rm(&m, size);
                let b = if opcode == 0xc6 { d.imm8()? } else { d.imm_z()? };
                d.set(Op::Mov, a, b);
            } else if m.group == 7 && !m.rm.is_memory() {
                // XABORT and XBEGIN: transactions, which this processor does not have.
                d.number(if opcode == 0xc6 { 1 } else { d.z() })?;
            }
        }
        0xc8 => {
            d.stack_size();
            let frame = Operand::Imm(d.number(2)?);
            let level = d.imm8()?;
            d.set(Op::Enter, frame, level);
        }
        0xc9 => {
            d.stack_size();
            d.out.op = Op::Leave;
        }
        0xca | 0xcb => {
            let pop = if opcode == 0xca { Operand::Imm(d.number(2)?) } else { none };
            d.set(Op::RetFar, pop, none);
        }
        0xcc => d.out.op = Op::Int3,
        0xcd => {
            let n = d.imm8()?;
            d.set(Op::Int, n, none);
        }
        0xce if !long => d.out.op = Op::Into,
        0xcf => d.out.op = Op::Iret,
        0xd4 | 0xd5 if !long => super::system::adjust(d, opcode)?,
        // SALC, undocumented.
        0xd6 if !long => d.out.op = Op::Other,
        0xd7 => d.out.op = Op::Xlat,
        0xd8..=0xdf => super::x87::decode(d, opcode)?,
        0xe0..=0xe3 => {
            let op = [Op::Loopne, Op::Loope, Op::Loop, Op::Jcxz][usize::from(opcode & 3)];
            d.relative(op, 1)?;
        }
        0xe4..=0xe7 | 0xec..=0xef => {
            d.out.opsize = size.min(4);
            let acc = Operand::Reg { n: 0, size: d.out.opsize };
            let port = if opcode < 0xe8 { d.imm8()? } else { Operand::Reg { n: 2, size: 2 } };
            if opcode & 2 == 0 {
                d.set(Op::In, acc, port);
            } else {
                d.set(Op::Out, port, acc);
            }
        }
        0xe8 | 0xe9 => {
            let size = if long { 4 } else { d.z() };
            d.relative(if opcode == 0xe8 { Op::Call } else { Op::Jmp }, size)?;
        }
        0xeb => d.relative(Op::Jmp, 1)?,
        0xf1 => d.out.op = Op::Int1,
        0xf4 => d.out.op = Op::Hlt,
        0xf5 => d.out.op = Op::Cmc,
        0xf6 | 0xf7 => {
            d.out.opsize = size;
            let m = d.modrm()?;
            let a = d.rm(&m, size);
            match m.group {
                0 | 1 => {
                    let b = if opcode == 0xf6 { d.imm8()? } else { d.imm_z()? };
                    d.set(Op::Test, a, b);
                }
                n => {
                    let op = [Op::Not, Op::Neg, Op::Mul, Op::Imul, Op::Div, Op::Idiv][usize::from(n - 2)];
                    d.set(op, a, none);
                }
            }
        }
        0xf8 => d.out.op = Op::Clc,
        0xf9 => d.out.op = Op::Stc,
        0xfa => d.out.op = Op::Cli,
        0xfb => d.out.op = Op::Sti,
        0xfc => d.out.op = Op::Cld,
        0xfd => d.out.op = Op::Std,
        0xfe => {
            d.out.opsize = 1;
            let m = d.modrm()?;
            if m.group < 2 {
                d.single(if m.group == 0 { Op::Inc } else { Op::Dec }, &m, 1);
            }
        }
        0xff => {
            let m = d.modrm()?;
            match m.group {
                0 | 1 => d.single(if m.group == 0 { Op::Inc } else { Op::Dec }, &m, d.out.opsize),
                2 | 4 => {
                    d.branch_size();
                    d.single(if m.group == 2 { Op::Call } else { Op::Jmp }, &m, d.out.opsize);
                }
                3 | 5 if m.rm.is_memory() => {
                    d.single(if m.group == 3 { Op::CallFar } else { Op::JmpFar }, &m, d.out.opsize);
                }
                6 => {
                    d.stack_size();
                    d.single(Op::Push, &m, d.out.opsize);
                }
                _ => {}
            }
        }
        // What is left is invalid in this mode.
        _ => {}
    }
    Ok(())
}
