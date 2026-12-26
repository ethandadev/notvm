//! The system instructions, the segment loads and the BCD adjustments.

use super::modrm::{ModRm, Rm};
use super::{Decoder, Stop};
use crate::insn::{Op, Operand};
use crate::state::Mode;

/// DAA, DAS, AAA, AAS, and AAM and AAD with their base. None of them is in 64-bit code.
pub(super) fn adjust(d: &mut Decoder, opcode: u8) -> Result<(), Stop> {
    let (op, a) = match opcode {
        0x27 => (Op::Daa, Operand::None),
        0x2f => (Op::Das, Operand::None),
        0x37 => (Op::Aaa, Operand::None),
        0x3f => (Op::Aas, Operand::None),
        0xd4 => (Op::Aam, Operand::Imm(d.number(1)?)),
        _ => (Op::Aad, Operand::Imm(d.number(1)?)),
    };
    d.set(op, a, Operand::None);
    Ok(())
}

pub(super) fn arpl(d: &mut Decoder, m: &ModRm) {
    d.out.opsize = 2;
    let (a, b) = (d.rm(m, 2), d.register(m.reg, 2));
    d.set(Op::Arpl, a, b);
}

/// LES, LDS, LSS, LFS and LGS: a register and a far pointer in memory.
pub(super) fn load_far(d: &mut Decoder, m: &ModRm, op: Op) {
    if m.rm.is_memory() {
        let size = d.out.opsize;
        let (a, b) = (d.register(m.reg, size), d.rm(m, size));
        d.set(op, a, b);
    }
}

/// INVPCID, 66 0F 38 82: the type in a register, the descriptor in 16 bytes of memory.
pub(super) fn invalidate_pcid(d: &mut Decoder, m: &ModRm) {
    d.out.opsize = if d.mode == Mode::Long64 { 8 } else { 4 };
    d.out.op = Op::Invalid;
    if m.rm.is_memory() {
        let (a, b) = (d.register(m.reg, d.out.opsize), d.rm(m, 16));
        d.set(Op::Invpcid, a, b);
    }
}

/// The system part of the 0F map.
pub(super) fn two(d: &mut Decoder, opcode: u8) -> Result<(), Stop> {
    let none = Operand::None;
    let long = d.mode == Mode::Long64;
    match opcode {
        0x00 => {
            let m = d.modrm()?;
            let op = [Op::Sldt, Op::Str, Op::Lldt, Op::Ltr, Op::Verr, Op::Verw].get(usize::from(m.group));
            match op {
                Some(&op) => {
                    // A register is written at the operand size, memory always as 16 bits.
                    let store = m.group < 2 && !m.rm.is_memory();
                    let size = if store { d.out.opsize } else { 2 };
                    let a = d.rm(&m, size);
                    d.set(op, a, none);
                }
                None => d.out.op = Op::System,
            }
        }
        0x01 => group_seven(d)?,
        0x02 | 0x03 => {
            let m = d.modrm()?;
            let (a, b) = (d.register(m.reg, d.out.opsize), d.rm(&m, 2));
            d.set(if opcode == 0x02 { Op::Lar } else { Op::Lsl }, a, b);
        }
        0x06 => d.out.op = Op::Clts,
        0x08 => d.out.op = Op::Invd,
        // A processor without WBNOINVD runs it as WBINVD, which does no harm either way.
        0x09 => d.out.op = if d.out.rep == Some(0xf3) { Op::Wbnoinvd } else { Op::Wbinvd },
        // Prefetches, ENDBR and the other hints.
        0x0d | 0x18..=0x1e => {
            d.modrm()?;
            d.out.op = Op::Hint;
        }
        // Moves to and from control and debug registers: always registers, whatever mod says.
        0x20..=0x23 => {
            let b = d.byte()?;
            d.out.opsize = if long { 8 } else { 4 };
            let which = Operand::Imm(u64::from((b >> 3) & 7 | (d.rex & 4) << 1));
            let reg = Operand::Reg { n: b & 7 | (d.rex & 1) << 3, size: d.out.opsize };
            let op = if opcode & 1 == 0 { Op::MovCr } else { Op::MovDr };
            if opcode < 0x22 {
                d.set(op, reg, which);
            } else {
                d.set(op, which, reg);
            }
        }
        0x30 => d.out.op = Op::Wrmsr,
        0x32 => d.out.op = Op::Rdmsr,
        _ => d.out.op = Op::Rdpmc,
    }
    Ok(())
}

/// 0F 01: by the reg field with memory, and by the whole byte with a register.
fn group_seven(d: &mut Decoder) -> Result<(), Stop> {
    let none = Operand::None;
    let next = d.peek()?;
    let m = d.modrm()?;
    let tables = [Op::Sgdt, Op::Sidt, Op::Lgdt, Op::Lidt];
    d.out.op = Op::System;
    match (m.rm, m.group) {
        (Rm::Mem(_), 0..=3) => {
            if d.mode == Mode::Long64 {
                d.out.opsize = 8;
            }
            let a = d.rm(&m, 2);
            d.set(tables[usize::from(m.group)], a, none);
        }
        (Rm::Mem(_), 4 | 6) | (Rm::Reg(_), 4 | 6) => {
            let size = if m.group == 4 && !m.rm.is_memory() { d.out.opsize } else { 2 };
            let a = d.rm(&m, size);
            d.set(if m.group == 4 { Op::Smsw } else { Op::Lmsw }, a, none);
        }
        (Rm::Mem(_), 7) => {
            let a = d.rm(&m, 1);
            d.set(Op::Invlpg, a, none);
        }
        (Rm::Reg(_), 7) if next == 0xf8 && d.mode == Mode::Long64 => d.out.op = Op::Swapgs,
        (Rm::Reg(_), 7) if next == 0xf9 => d.out.op = Op::Rdtscp,
        (Rm::Reg(_), 1) if next == 0xca => d.out.op = Op::Clac,
        (Rm::Reg(_), 1) if next == 0xcb => d.out.op = Op::Stac,
        _ => {}
    }
    Ok(())
}
