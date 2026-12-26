//! The 0F, 0F38 and 0F3A maps, and VEX and EVEX.

use super::{Decoder, Stop};
use crate::insn::{Op, Operand};
use crate::state::{Mode, FS, GS};

pub(super) fn decode(d: &mut Decoder, opcode: u8) -> Result<(), Stop> {
    let none = Operand::None;
    let size = d.out.opsize;
    match opcode {
        0x00 | 0x01 | 0x02 | 0x03 | 0x0d | 0x18..=0x1f => {
            let m = d.modrm()?;
            if opcode == 0x1f {
                let a = d.rm(&m, size);
                d.set(Op::Nop, a, none);
            } else {
                d.out.op = Op::System;
            }
        }
        0x05 => d.out.op = Op::Syscall,
        0x06 | 0x08 | 0x09 => d.out.op = Op::System,
        0x07 => d.out.op = Op::Sysret,
        0x0b => d.out.op = Op::Ud2,
        0x0e => d.out.op = Op::Simd,
        0x0f => {
            // 3DNow!: the operation is the byte after the address.
            d.modrm()?;
            d.number(1)?;
            d.out.op = Op::Other;
        }
        // Moves to and from control and debug registers: always registers, whatever mod says.
        0x20..=0x23 => {
            d.byte()?;
            d.out.op = Op::System;
        }
        0x30 | 0x32 | 0x33 => d.out.op = Op::System,
        0x31 => d.out.op = Op::Rdtsc,
        0x34 => d.out.op = Op::Sysenter,
        0x35 => d.out.op = Op::Sysexit,
        0x37 => d.out.op = Op::Other,
        0x38 => {
            d.byte()?;
            d.modrm()?;
            d.out.op = Op::Simd;
        }
        0x3a => {
            d.byte()?;
            d.modrm()?;
            d.number(1)?;
            d.out.op = Op::Simd;
        }
        0x40..=0x4f => {
            let m = d.modrm()?;
            let (a, b) = (d.register(m.reg, size), d.rm(&m, size));
            d.out.cc = opcode & 15;
            d.set(Op::Cmovcc, a, b);
        }
        0x70..=0x73 | 0xc2 | 0xc4..=0xc6 => {
            d.modrm()?;
            d.number(1)?;
            d.out.op = Op::Simd;
        }
        0x77 => d.out.op = Op::Simd,
        0x80..=0x8f => {
            d.out.cc = opcode & 15;
            let size = if d.mode == Mode::Long64 { 4 } else { size.min(4) };
            d.relative(Op::Jcc, size)?;
        }
        0x90..=0x9f => {
            d.out.opsize = 1;
            let m = d.modrm()?;
            let a = d.rm(&m, 1);
            d.out.cc = opcode & 15;
            d.set(Op::Setcc, a, none);
        }
        0xa0 | 0xa1 | 0xa8 | 0xa9 => {
            d.stack_size();
            let seg = Operand::Seg(if opcode < 0xa8 { FS } else { GS } as u8);
            d.set(if opcode & 1 == 0 { Op::Push } else { Op::Pop }, seg, none);
        }
        0xa2 => d.out.op = Op::Cpuid,
        0xaa => d.out.op = Op::System,
        0xa3 | 0xab | 0xb3 | 0xbb => {
            let op = match opcode {
                0xa3 => Op::Bt,
                0xab => Op::Bts,
                0xb3 => Op::Btr,
                _ => Op::Btc,
            };
            let m = d.modrm()?;
            let (a, b) = (d.rm(&m, size), d.register(m.reg, size));
            d.set(op, a, b);
        }
        0xa4 | 0xa5 | 0xac | 0xad => {
            let m = d.modrm()?;
            let (a, b) = (d.rm(&m, size), d.register(m.reg, size));
            let c = if opcode & 1 == 0 { Operand::Imm(d.number(1)?) } else { Operand::Reg { n: 1, size: 1 } };
            d.out.op = if opcode < 0xa8 { Op::Shld } else { Op::Shrd };
            d.out.operands = [a, b, c];
        }
        // Fences, FXSAVE and the like.
        0xae => {
            d.modrm()?;
            d.out.op = Op::System;
        }
        0xaf => {
            let m = d.modrm()?;
            let (a, b) = (d.register(m.reg, size), d.rm(&m, size));
            d.set(Op::Imul, a, b);
        }
        0xb0 | 0xb1 | 0xc0 | 0xc1 => {
            let size = if opcode & 1 == 0 { 1 } else { size };
            d.out.opsize = size;
            let m = d.modrm()?;
            let (a, b) = (d.rm(&m, size), d.register(m.reg, size));
            d.set(if opcode < 0xc0 { Op::Cmpxchg } else { Op::Xadd }, a, b);
        }
        // LSS, LFS, LGS.
        0xb2 | 0xb4 | 0xb5 => {
            let m = d.modrm()?;
            d.out.op = if m.rm.is_memory() { Op::System } else { Op::Invalid };
        }
        0xb6 | 0xb7 | 0xbe | 0xbf => {
            let m = d.modrm()?;
            let from = if opcode & 1 == 0 { 1 } else { 2 };
            let (a, b) = (d.register(m.reg, size), d.rm(&m, from));
            d.set(if opcode < 0xbe { Op::Movzx } else { Op::Movsx }, a, b);
        }
        0xb8 => {
            let m = d.modrm()?;
            if d.out.rep == Some(0xf3) {
                let (a, b) = (d.register(m.reg, size), d.rm(&m, size));
                d.set(Op::Popcnt, a, b);
            }
        }
        // UD1 and UD0.
        0xb9 | 0xff => {
            d.modrm()?;
            d.out.op = Op::Ud1;
        }
        0xba => {
            let m = d.modrm()?;
            let a = d.rm(&m, size);
            let b = Operand::Imm(d.number(1)?);
            if m.group >= 4 {
                d.set([Op::Bt, Op::Bts, Op::Btr, Op::Btc][usize::from(m.group - 4)], a, b);
            }
        }
        0xbc | 0xbd => {
            let m = d.modrm()?;
            let (a, b) = (d.register(m.reg, size), d.rm(&m, size));
            let op = match (opcode, d.out.rep == Some(0xf3)) {
                (0xbc, false) => Op::Bsf,
                (0xbd, false) => Op::Bsr,
                (0xbc, true) => Op::Tzcnt,
                _ => Op::Lzcnt,
            };
            d.set(op, a, b);
        }
        0xc3 => {
            let m = d.modrm()?;
            if m.rm.is_memory() {
                let (a, b) = (d.rm(&m, size), d.register(m.reg, size));
                d.set(Op::Movnti, a, b);
            }
        }
        0xc7 => {
            let m = d.modrm()?;
            match (m.group, m.rm.is_memory()) {
                // CMPXCHG8B, or 16B with REX.W.
                (1, true) => {
                    let a = d.rm(&m, size.max(4));
                    d.set(Op::Cmpxchg8b, a, none);
                }
                // VMPTRLD and friends, RDRAND, RDSEED.
                (6 | 7, _) | (3..=5, true) => d.out.op = Op::System,
                _ => {}
            }
        }
        0xc8..=0xcf => {
            let a = Operand::Reg { n: opcode & 7 | (d.rex & 1) << 3, size };
            d.set(Op::Bswap, a, none);
        }
        // MMX and SSE.
        0x10..=0x17 | 0x28..=0x2f | 0x50..=0x6f | 0x74..=0x76 | 0x78 | 0x79 | 0x7c..=0x7f | 0xd0..=0xfe => {
            d.modrm()?;
            d.out.op = Op::Simd;
        }
        _ => {}
    }
    Ok(())
}

/// VEX is read to its end and refused.
pub(super) fn vex(d: &mut Decoder, prefix: u8) -> Result<(), Stop> {
    let first = d.byte()?;
    let map = if prefix == 0xc4 {
        d.byte()?;
        first & 0x1f
    } else {
        1
    };
    rest_of_vector(d, map)
}

/// EVEX (AVX-512), likewise.
pub(super) fn evex(d: &mut Decoder) -> Result<(), Stop> {
    let first = d.byte()?;
    d.byte()?;
    d.byte()?;
    rest_of_vector(d, first & 7)
}

fn rest_of_vector(d: &mut Decoder, map: u8) -> Result<(), Stop> {
    let opcode = d.byte()?;
    // VZEROUPPER and VZEROALL have no ModRM.
    if !(map == 1 && opcode == 0x77) {
        d.modrm()?;
    }
    if map == 3 || (map == 1 && matches!(opcode, 0x70..=0x73 | 0xc2 | 0xc4..=0xc6)) {
        d.number(1)?;
    }
    d.out.op = Op::Vex;
    Ok(())
}
