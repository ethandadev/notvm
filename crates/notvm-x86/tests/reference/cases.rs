//! Random cases: an instruction of each kind, on registers, flags and memory that are often at an
//! edge. Nothing here may fault, since the processor that records them is not caught doing so.

use notvm_x86::flags::{AF, CF, DF, OF, PF, SF, ZF};

use super::{decode, Case, Mode, Op, Operand, DATA, WINDOW};

pub struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u64) as usize]
    }

    fn value(&mut self) -> u64 {
        let bits = self.pick(&[8, 16, 32, 64]);
        match self.below(8) {
            0 => 0,
            1 => self.below(4),
            2 => u64::MAX >> (64 - bits),
            3 => 1 << (bits - 1),
            4 => (1u64 << (bits - 1)) - 1,
            5 => self.below(70),
            _ => self.next(),
        }
    }
}

/// An encoding being put together.
struct Encoding {
    size: u8,
    code: Vec<u8>,
}

/// Registers an operand may name: not RSP, and not RBX, which holds the address of memory.
const REGISTERS: [u8; 9] = [0, 1, 2, 5, 6, 7, 8, 9, 13];

/// `opcode` with a ModRM byte: `reg` in the reg field (a register, or a group's number) against a
/// register or `[rbx + disp]`.
fn modrm(r: &mut Random, size: u8, opcode: &[u8], reg: u8) -> Encoding {
    let memory = r.below(3) == 0;
    let rm = if memory { 3 } else { r.pick(&REGISTERS) };
    let mut code = Vec::new();
    if size == 2 {
        code.push(0x66);
    }
    let rex = 0x40 | u8::from(size == 8) << 3 | (reg >> 3) << 2 | rm >> 3;
    // A REX prefix with no bit set still turns AH into SPL: leave it out now and then only.
    if rex != 0x40 || r.below(8) == 0 {
        code.push(rex);
    }
    code.extend_from_slice(opcode);
    if memory {
        code.extend([0x40 | (reg & 7) << 3 | 3, r.below(24) as u8]);
    } else {
        code.push(0xc0 | (reg & 7) << 3 | rm & 7);
    }
    Encoding { size, code }
}

/// Without REX, registers 4 to 7 as bytes are AH to BH; 4 would be RSP with one.
fn byte_reg(r: &mut Random) -> u8 {
    r.pick(&[0, 1, 2, 4, 5, 6, 8, 9])
}

/// An immediate of the operand's size, as Iz encodes it.
fn immediate(r: &mut Random, size: u8, e: &mut Encoding) {
    let v = r.value().to_le_bytes();
    e.code.extend_from_slice(&v[..usize::from(size.min(4))]);
}

fn group(r: &mut Random, byte_opcode: u8, size: u8, n: u8) -> Encoding {
    modrm(r, size, &[byte_opcode | u8::from(size != 1)], n)
}

fn instruction(r: &mut Random, c: &mut Case) -> Vec<u8> {
    let size: u8 = r.pick(&[1, 2, 4, 8]);
    let wide: u8 = r.pick(&[2, 4, 8]);
    let reg = if size == 1 { byte_reg(r) } else { r.pick(&REGISTERS) };
    let wreg = r.pick(&REGISTERS);
    match r.below(34) {
        // ADD to CMP with two operands, each direction.
        0..=2 => {
            let op = (r.below(8) as u8) << 3 | (r.below(2) as u8) << 1 | u8::from(size != 1);
            modrm(r, size, &[op], reg).code
        }
        // And with an immediate.
        3 => {
            let n = r.below(8) as u8;
            let short = size != 1 && r.below(2) == 0;
            let mut e = modrm(
                r,
                size,
                &[if size == 1 {
                    0x80
                } else if short {
                    0x83
                } else {
                    0x81
                }],
                n,
            );
            immediate(r, if short { 1 } else { size }, &mut e);
            e.code
        }
        4 => {
            let op = (r.below(8) as u8) << 3 | 4 | u8::from(size != 1);
            let mut code = prefixes(size);
            code.push(op);
            let mut e = Encoding { size, code };
            immediate(r, e.size, &mut e);
            e.code
        }
        // TEST, XCHG and MOV.
        5 => {
            let base = r.pick(&[0x84, 0x86, 0x88, 0x8a]);
            modrm(r, size, &[base | u8::from(size != 1)], reg).code
        }
        6 => {
            let mut e = group(r, 0xc6, size, 0);
            immediate(r, size, &mut e);
            e.code
        }
        7 => {
            // MOV and XCHG with the register in the opcode.
            if r.below(2) == 0 {
                let mut code = prefixes(wide);
                code.push(0x90 + r.pick(&[1, 2, 5, 6, 7]));
                code
            } else {
                let mut code = prefixes(wide);
                code.push(0xb8 + r.pick(&[0, 1, 2, 5, 6, 7]));
                code.extend_from_slice(&r.value().to_le_bytes()[..usize::from(wide)]);
                code
            }
        }
        // MOVZX, MOVSX, MOVSXD.
        8 => {
            // MOVSXD with REX.W only: without it Rosetta 2 extends where the manual does not.
            if r.below(4) == 0 {
                modrm(r, 8, &[0x63], wreg).code
            } else {
                let op = r.pick(&[0xb6, 0xb7, 0xbe, 0xbf]);
                modrm(r, wide, &[0x0f, op], wreg).code
            }
        }
        // INC, DEC, NOT, NEG.
        9 => {
            let n = r.below(2) as u8;
            group(r, 0xfe, size, n).code
        }
        10 => {
            let n = 2 + r.below(2) as u8;
            group(r, 0xf6, size, n).code
        }
        11 => {
            let mut e = group(r, 0xf6, size, 0);
            immediate(r, size, &mut e);
            e.code
        }
        // MUL, IMUL.
        12 => {
            let n = 4 + r.below(2) as u8;
            group(r, 0xf6, size, n).code
        }
        13 => match r.below(3) {
            0 => modrm(r, wide, &[0x0f, 0xaf], wreg).code,
            1 => {
                let mut e = modrm(r, wide, &[0x6b], wreg);
                immediate(r, 1, &mut e);
                e.code
            }
            _ => {
                let mut e = modrm(r, wide, &[0x69], wreg);
                immediate(r, wide, &mut e);
                e.code
            }
        },
        // DIV and IDIV by RSI, with a dividend small enough for the quotient.
        14 => {
            let signed = r.below(2) == 0;
            let bits = 8 * u32::from(size);
            let mask = u64::MAX >> (64 - bits);
            let mut divisor = r.value() & mask;
            if divisor == 0 {
                divisor = 3;
            }
            let (low, high) = if signed {
                // A quotient of at most half the range times the divisor, plus a remainder.
                let d = i128::from(notvm_x86::flags::extend(divisor, size));
                let q = i128::from(notvm_x86::flags::extend(r.value(), size)) / 2;
                let extra = i128::from(r.below(1000)) % d.abs();
                let n = q * d + if q * d < 0 { -extra } else { extra };
                (n as u64 & mask, (n >> bits) as u64 & mask)
            } else {
                (r.value() & mask, r.value() % divisor)
            };
            // A byte divides AX, the rest rDX:rAX. The divisor is SIL, SI, ESI or RSI.
            c.gpr[0] = if size == 1 { low | high << 8 } else { low };
            c.gpr[2] = high;
            c.gpr[6] = divisor;
            let mut code = prefixes(size);
            if size == 1 {
                code.push(0x40);
            }
            code.extend([0xf6 | u8::from(size != 1), 0xc0 | if signed { 7 } else { 6 } << 3 | 6]);
            code
        }
        // Shifts and rotates: by 1, by CL, by an immediate.
        15..=17 => {
            let n = r.below(8) as u8;
            let how = r.pick(&[0xc0, 0xd0, 0xd2]);
            let mut e = group(r, how, size, n);
            if how == 0xc0 {
                immediate(r, 1, &mut e);
            }
            e.code
        }
        // SHLD and SHRD, never by more than the operand has.
        18 => {
            let op = r.pick(&[0xa4, 0xa5, 0xac, 0xad]);
            let most = if wide == 2 { 16 } else { 255 };
            if op & 1 == 1 {
                c.gpr[1] = c.gpr[1] & !0xff | r.below(most);
            }
            let mut e = modrm(r, wide, &[0x0f, op], wreg);
            // With a count in CL, neither operand may change it.
            if op & 1 == 0 {
                e.code.push(r.below(most) as u8);
            }
            e.code
        }
        // BT and friends, with the bit's number in a register or an immediate.
        19 => {
            if r.below(2) == 0 {
                let n = 4 + r.below(4) as u8;
                let mut e = modrm(r, wide, &[0x0f, 0xba], n);
                immediate(r, 1, &mut e);
                e.code
            } else {
                let op = r.pick(&[0xa3, 0xab, 0xb3, 0xbb]);
                // A number that keeps a memory access inside the window.
                c.gpr[2] = r.below(256);
                c.gpr[3] = DATA + 8;
                if r.below(3) == 0 {
                    c.gpr[2] = (r.below(64) as i64).wrapping_neg() as u64;
                }
                modrm(r, wide, &[0x0f, op], 2).code
            }
        }
        20 => {
            let op = r.pick(&[0xbc, 0xbd]);
            modrm(r, wide, &[0x0f, op], wreg).code
        }
        21 => {
            let mut e = modrm(r, wide, &[0x0f, 0xb8], wreg);
            e.code.insert(0, 0xf3);
            e.code
        }
        // BSWAP of 32 or 64 bits.
        22 => {
            let mut code = prefixes(if wide == 2 { 4 } else { wide });
            code.extend([0x0f, 0xc8 + r.pick(&[0, 1, 2, 5, 6, 7])]);
            code
        }
        // XADD and CMPXCHG.
        23 => {
            let op = r.pick(&[0xb0, 0xc0]);
            if r.below(3) == 0 {
                c.gpr[0] = c.gpr[1];
            }
            modrm(r, size, &[0x0f, op | u8::from(size != 1)], reg).code
        }
        // CMPXCHG8B and 16B at [rbx], equal half the time.
        24 => {
            let wide = r.below(2) == 0;
            let at = 16;
            c.gpr[3] = DATA + at as u64;
            if r.below(2) == 0 {
                let half = if wide { 8 } else { 4 };
                let read = |from: usize| (0..half).fold(0u64, |v, i| v | u64::from(c.mem[from + i]) << (8 * i));
                c.gpr[0] = read(at);
                c.gpr[2] = read(at + half);
            }
            let mut code = if wide { vec![0x48] } else { Vec::new() };
            code.extend([0x0f, 0xc7, 0x0b]);
            code
        }
        // CMOVcc and SETcc.
        25 => {
            let cc = r.below(16) as u8;
            if r.below(2) == 0 {
                modrm(r, wide, &[0x0f, 0x40 + cc], wreg).code
            } else {
                modrm(r, 1, &[0x0f, 0x90 + cc], 0).code
            }
        }
        // LEA with every addressing form.
        26 => {
            let md = r.below(3) as u8;
            let rm = r.pick(&[0, 1, 2, 4, 5, 6, 7]);
            let mut code = Vec::new();
            if r.below(3) == 0 {
                code.push(0x67);
            }
            if wide == 2 {
                code.push(0x66);
            }
            let rex = 0x40 | u8::from(wide == 8) << 3 | (r.below(8) as u8 & 3);
            code.extend([rex, 0x8d, md << 6 | (wreg & 7) << 3 | rm]);
            let mut base = rm;
            if rm == 4 {
                let sib = r.next() as u8;
                code.push(sib);
                base = sib & 7;
            }
            let displacement = match md {
                1 => 1,
                2 => 4,
                // RIP or no base.
                _ if base == 5 => 4,
                _ => 0,
            };
            code.extend_from_slice(&r.next().to_le_bytes()[..displacement]);
            code
        }
        // The accumulator and flags.
        27 => {
            let op = r.pick(&[0x98, 0x99, 0x9e, 0x9f, 0xf5, 0xf8, 0xf9, 0xfc, 0xfd, 0xd7]);
            if op == 0xd7 {
                c.gpr[0] = c.gpr[0] & !0xff | r.below(WINDOW as u64);
                c.gpr[3] = DATA;
            }
            let mut code = prefixes(if matches!(op, 0x98 | 0x99) { wide } else { 4 });
            code.push(op);
            code
        }
        // PUSH and POP, PUSHF and POPF.
        28 => match r.below(5) {
            0 => vec![0x50 + r.pick(&[0, 1, 4, 6]), 0x58 + r.pick(&[0, 2, 4, 7])],
            1 => {
                let mut code = vec![0x68];
                code.extend_from_slice(&r.value().to_le_bytes()[..4]);
                code.extend([0x66, 0x6a, r.next() as u8, 0x66, 0x59]);
                code
            }
            // PUSH [rbx]; POP [rsp + 8]
            2 => vec![0xff, 0x33, 0x8f, 0x44, 0x24, 0x08],
            3 => vec![0x9c, 0x5a],
            _ => {
                // POPF of flags that harm nothing, then PUSHF.
                c.gpr[0] = r.next() & (CF | PF | AF | ZF | SF | OF | DF) | 0x202;
                vec![0x50, 0x9d, 0x9c, 0x59]
            }
        },
        // ENTER and LEAVE.
        29 => {
            c.gpr[5] = DATA + 56;
            let level = r.below(3) as u8;
            let mut code = vec![0xc8, 8, 0, level];
            if r.below(2) == 0 {
                code.push(0xc9);
            }
            code
        }
        // Jumps, LOOP, calls and returns.
        30 => match r.below(4) {
            // Jcc over INC ECX, short and near.
            0 => {
                let cc = r.below(16) as u8;
                if r.below(2) == 0 {
                    vec![0x70 + cc, 2, 0xff, 0xc1]
                } else {
                    vec![0x0f, 0x80 + cc, 2, 0, 0, 0, 0xff, 0xc1]
                }
            }
            // INC EAX; LOOPcc back.
            1 => {
                c.gpr[1] = 1 + r.below(5);
                vec![0xff, 0xc0, 0xe0 + r.below(3) as u8, 0xfc]
            }
            // JRCXZ or JECXZ over INC EDX.
            2 => {
                if r.below(2) == 0 {
                    c.gpr[1] &= !0xffff_ffff;
                }
                let mut code = if r.below(2) == 0 { vec![0x67] } else { Vec::new() };
                code.extend([0xe3, 2, 0xff, 0xc2]);
                code
            }
            // CALL a RET that comes back to a jump over it; then CALL the next instruction.
            _ => {
                if r.below(2) == 0 {
                    vec![0xe8, 2, 0, 0, 0, 0xeb, 1, 0xc3]
                } else {
                    vec![0xe8, 0, 0, 0, 0, 0x58]
                }
            }
        },
        // Strings, forwards and back, with and without REP.
        _ => {
            c.gpr[1] = r.below(5);
            c.gpr[6] = DATA + 24 + r.below(9);
            c.gpr[7] = DATA + 24 + r.below(9);
            c.flags = c.flags & !DF | if r.below(2) == 0 { DF } else { 0 };
            // Small alphabets make CMPS and SCAS run on.
            if r.below(2) == 0 {
                for b in &mut c.mem {
                    *b &= u8::from(r.below(4) == 0);
                }
                c.gpr[0] &= 1;
            }
            let op = r.pick(&[0xa4, 0xa6, 0xaa, 0xac, 0xae]);
            let mut code = Vec::new();
            if r.below(3) != 0 {
                code.push(if r.below(2) == 0 { 0xf3 } else { 0xf2 });
            }
            code.extend(prefixes(size));
            code.push(op | u8::from(size != 1));
            code
        }
    }
}

fn prefixes(size: u8) -> Vec<u8> {
    match size {
        2 => vec![0x66],
        8 => vec![0x48],
        _ => Vec::new(),
    }
}

/// Whether any instruction of the case reads or writes the window.
fn reaches_memory(mut code: &[u8]) -> bool {
    use Op::*;
    while let Ok(i) = decode(code, Mode::Long64) {
        let implicit = matches!(
            i.op,
            Movs | Cmps | Stos | Lods | Scas | Xlat | Push | Pop | Pushf | Popf | Enter | Leave | Call | Ret
        );
        if implicit || i.op != Lea && i.operands.iter().any(|o| matches!(o, Operand::Mem { .. })) {
            return true;
        }
        code = &code[usize::from(i.len)..];
    }
    false
}

pub fn generate(seed: u64, count: usize) -> impl Iterator<Item = Case> {
    let mut r = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    (0..count).map(move |_| {
        let mut c = Case { code: Vec::new(), gpr: [0; 16], flags: 0, mem: [0; WINDOW] };
        for n in REGISTERS {
            c.gpr[usize::from(n)] = r.value();
        }
        c.gpr[3] = DATA + 8;
        c.gpr[4] = DATA + 40;
        c.flags = r.next() & (CF | PF | AF | ZF | SF | OF);
        for chunk in c.mem.chunks_mut(8) {
            chunk.copy_from_slice(&r.value().to_le_bytes());
        }
        c.code = instruction(&mut r, &mut c);
        if !reaches_memory(&c.code) {
            // Keeps the recorded file small.
            c.mem = [0; WINDOW];
        }
        c
    })
}
