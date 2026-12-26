//! Random blocks of 1 to 20 instructions of the translated kinds, encoded by hand. Memory is
//! reached only through registers the block never writes, so that every access lands in the data:
//! RBP and R14 point into the middle of it, RSP has its own part, R13 is an index of 16 and R12 a
//! small number for BT. Where ordered instructions would refuse an access, it is aligned.

use notvm_x86::flags::{AF, CF, DF, OF, PF, SF, ZF};
use notvm_xlate::Order;

use super::{Start, CODE, DATA, REGION};

struct Random(u64);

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

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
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

/// The registers a block may write.
const WRITTEN: [u8; 11] = [0, 1, 2, 3, 6, 7, 8, 9, 10, 11, 15];

#[derive(Clone, Copy)]
enum Rm {
    Reg(u8),
    Mem {
        base: u8,
        index: bool,
        disp: i32,
    },
    /// Relative to the next instruction, which lands this far into the data.
    Rip(u64),
}

struct Generator {
    r: Random,
    order: Order,
    code: Vec<u8>,
    /// The segment prefix of the next memory operand.
    segment: u8,
    /// The stack and RBP are spent, after a LEAVE.
    left: bool,
    /// Where a RIP-relative displacement waits for its instruction's end, and its target.
    relative: Option<(usize, u64)>,
}

impl Generator {
    /// A register for a byte or a larger operand: without REX 4 to 7 are AH to BH.
    fn register(&mut self, size: u8, high: bool) -> u8 {
        match size {
            1 if high => self.r.pick(&[0, 1, 2, 3, 4, 5, 6, 7]),
            1 => self.r.pick(&[0, 1, 2, 3, 8, 9, 10, 11, 15]),
            _ => self.r.pick(&WRITTEN),
        }
    }

    /// A memory operand of `size` bytes. `aligned` when it must not cross 16.
    fn memory(&mut self, size: u8, plain_registers: bool, aligned: bool) -> Rm {
        // After a LEAVE, RBP holds what was popped. A high byte has no other base to use.
        assert!(!(plain_registers && self.left));
        if !plain_registers && self.r.one_in(12) {
            let mut at = 0x700 + self.r.below(0x100);
            if aligned || self.order == Order::Acquire {
                at &= !(u64::from(size) - 1);
            }
            return Rm::Rip(at);
        }
        let base = match () {
            () if plain_registers => 5,
            () if self.left => self.r.pick(&[14, 4]),
            () => self.r.pick(&[5, 14, 14, 4]),
        };
        let index = !plain_registers && base != 4 && self.r.one_in(5);
        let mut disp = self.r.below(192) as i32 - 96;
        if base == 4 {
            disp = self.r.below(64) as i32;
        }
        if aligned || self.order == Order::Acquire {
            disp &= -i32::from(size);
        }
        if base != 4 && self.r.one_in(8) {
            self.segment = self.r.pick(&[0x64, 0x65]);
        }
        Rm::Mem { base, index, disp }
    }

    fn operand(&mut self, size: u8, high: bool, aligned: bool) -> Rm {
        if self.r.one_in(3) && !(high && self.left) {
            self.memory(size, high, aligned)
        } else {
            Rm::Reg(self.register(size, high))
        }
    }

    /// Prefixes, opcode and ModRM. `reg` is a register or a group's number. `high` says that byte
    /// registers 4 to 7 are AH to BH, which forbids a REX prefix.
    fn put(&mut self, size: u8, prefix: &[u8], opcode: &[u8], reg: u8, rm: Rm, high: bool) {
        self.code.extend_from_slice(prefix);
        let segment = std::mem::take(&mut self.segment);
        if segment != 0 && matches!(rm, Rm::Mem { .. } | Rm::Rip(_)) {
            self.code.push(segment);
        }
        if size == 2 {
            self.code.push(0x66);
        }
        let (b, x) = match rm {
            Rm::Reg(n) => (n >> 3, 0),
            Rm::Mem { base, index, .. } => (base >> 3, u8::from(index)),
            Rm::Rip(_) => (0, 0),
        };
        let mut rex = 0x40 | u8::from(size == 8) << 3 | (reg >> 3) << 2 | x << 1 | b;
        if high {
            assert_eq!(rex, 0x40, "no REX with a high byte");
            rex = 0;
        }
        // Now and then a REX with no bit set, which makes 4 to 7 SPL to DIL: not used on bytes.
        if rex != 0 && (rex != 0x40 || (size != 1 && self.r.one_in(16))) {
            self.code.push(rex);
        }
        self.code.extend_from_slice(opcode);
        match rm {
            Rm::Rip(at) => {
                self.code.push((reg & 7) << 3 | 5);
                self.relative = Some((self.code.len(), at));
                self.code.extend([0; 4]);
            }
            Rm::Reg(n) => self.code.push(0xc0 | (reg & 7) << 3 | n & 7),
            Rm::Mem { base, index, disp } => {
                let short = (-128..128).contains(&disp) && !self.r.one_in(8);
                let md = if short { 0x40 } else { 0x80 };
                if index {
                    // R13 times 1 or 2.
                    let scale = self.r.below(2) as u8;
                    self.code.extend([md | (reg & 7) << 3 | 4, scale << 6 | 5 << 3 | base & 7]);
                } else if base & 7 == 4 {
                    self.code.extend([md | (reg & 7) << 3 | 4, 0x24]);
                } else {
                    self.code.push(md | (reg & 7) << 3 | base & 7);
                }
                let bytes = disp.to_le_bytes();
                self.code.extend_from_slice(if short { &bytes[..1] } else { &bytes });
            }
        }
    }

    /// Fill in the displacement of a RIP-relative operand, now that the instruction has ended. A
    /// segment's base, already in the address, is taken off again.
    fn finish_relative(&mut self, fs: u64, gs: u64) {
        let Some((field, at)) = self.relative.take() else { return };
        let segment = self.code[..field].iter().rev().skip(1).take(6).find(|b| matches!(b, 0x64 | 0x65));
        let base = match segment {
            Some(0x64) => fs,
            Some(0x65) => gs,
            _ => 0,
        };
        let disp = (DATA - CODE + at).wrapping_sub(base).wrapping_sub(self.code.len() as u64) as u32;
        self.code[field..field + 4].copy_from_slice(&disp.to_le_bytes());
    }

    fn immediate(&mut self, bytes: u8) {
        let v = self.r.value().to_le_bytes();
        self.code.extend_from_slice(&v[..usize::from(bytes)]);
    }

    /// An instruction of a ModRM byte whose reg field is a register.
    fn two(&mut self, size: u8, prefix: &[u8], opcode: &[u8], rm_high: bool, aligned: bool) {
        let high = size == 1 && rm_high && self.r.one_in(3);
        let reg = self.register(size, high);
        let rm = self.operand(size, high, aligned);
        self.put(size, prefix, opcode, reg, rm, high);
    }

    /// One whose reg field chooses the operation.
    fn group(&mut self, size: u8, prefix: &[u8], opcode: &[u8], number: u8, aligned: bool) {
        let high = size == 1 && self.r.one_in(3);
        let rm = self.operand(size, high, aligned);
        self.put(size, prefix, opcode, number, rm, high);
    }

    fn plain_prefixes(&mut self, size: u8) {
        if size == 2 {
            self.code.push(0x66);
        } else if size == 8 {
            self.code.push(0x48);
        }
    }

    /// Sometimes a prefix for 32-bit addresses, which does nothing to the stack's: 64 bits always.
    fn idle_prefix(&mut self) {
        if self.r.one_in(8) {
            self.code.push(0x67);
        }
    }

    fn instruction(&mut self) {
        let size: u8 = self.r.pick(&[1, 2, 4, 8]);
        let wide: u8 = self.r.pick(&[2, 4, 4, 8, 8]);
        let low = u8::from(size != 1);
        match self.r.below(40) {
            // ADD to CMP.
            0..=4 => {
                let op = (self.r.below(8) as u8) << 3 | (self.r.below(2) as u8) << 1 | low;
                self.two(size, &[], &[op], true, false);
            }
            5 => {
                let n = self.r.below(8) as u8;
                let short = size != 1 && self.r.one_in(2);
                let op = if size == 1 {
                    0x80
                } else if short {
                    0x83
                } else {
                    0x81
                };
                self.group(size, &[], &[op], n, false);
                self.immediate(if short { 1 } else { size.min(4) });
            }
            6 => {
                self.plain_prefixes(size);
                self.code.push((self.r.below(8) as u8) << 3 | 4 | low);
                self.immediate(size.min(4));
            }
            // LOCK: to memory, from a register or an immediate.
            7 => {
                let n = self.r.below(7) as u8;
                let rm = self.memory(size, false, true);
                if self.r.one_in(2) {
                    let reg = self.register(size, false);
                    self.put(size, &[0xf0], &[n << 3 | low], reg, rm, false);
                } else {
                    self.put(size, &[0xf0], &[0x80 | low], n, rm, false);
                    self.immediate(size.min(4));
                }
            }
            // TEST, XCHG, MOV.
            8 => {
                let base = self.r.pick(&[0x84, 0x86, 0x88, 0x88, 0x8a, 0x8a]);
                self.two(size, &[], &[base | low], true, base == 0x86);
            }
            9 => {
                self.group(size, &[], &[0xc6 | low], 0, false);
                self.immediate(size.min(4));
            }
            10 => {
                if self.r.one_in(2) {
                    let n = self.r.pick(&[1, 2, 3, 6, 7]);
                    self.plain_prefixes(wide);
                    self.code.push(0x90 + n);
                } else {
                    let n = self.r.pick(&[0, 1, 2, 3, 6, 7]);
                    self.plain_prefixes(wide);
                    self.code.push(0xb8 + n);
                    self.immediate(wide);
                }
            }
            11 => {
                let op = self.r.pick(&[0xb6, 0xb7, 0xbe, 0xbf, 0x63]);
                let from: u8 = if op & 1 == 0 { 1 } else { 2 };
                let reg = self.register(8, false);
                if op == 0x63 {
                    let rm = self.operand(4, false, false);
                    let to = if wide == 2 { 8 } else { wide };
                    self.put(to, &[], &[0x63], reg, rm, false);
                } else {
                    let rm = self.operand(from, false, false);
                    self.put(wide, &[], &[0x0f, op], reg, rm, false);
                }
            }
            // INC, DEC, NOT, NEG, sometimes locked.
            12 | 13 => {
                let (op, n) = self.r.pick(&[(0xfe, 0), (0xfe, 1), (0xf6, 2), (0xf6, 3)]);
                if self.r.one_in(6) {
                    let rm = self.memory(size, false, true);
                    self.put(size, &[0xf0], &[op | low], n, rm, false);
                } else {
                    self.group(size, &[], &[op | low], n, false);
                }
            }
            14 => {
                self.group(size, &[], &[0xf6 | low], 0, false);
                self.immediate(size.min(4));
            }
            // MUL and IMUL.
            15 => {
                let n = 4 + self.r.below(2) as u8;
                self.group(size, &[], &[0xf6 | low], n, false);
            }
            16 => {
                let reg = self.register(8, false);
                let rm = self.operand(wide, false, false);
                match self.r.below(3) {
                    0 => self.put(wide, &[], &[0x0f, 0xaf], reg, rm, false),
                    1 => {
                        self.put(wide, &[], &[0x6b], reg, rm, false);
                        self.immediate(1);
                    }
                    _ => {
                        self.put(wide, &[], &[0x69], reg, rm, false);
                        self.immediate(wide.min(4));
                    }
                }
            }
            // Shifts and rotates: by 1, by CL, by an immediate.
            17..=20 => {
                let n = self.r.below(8) as u8;
                let how = self.r.pick(&[0xc0, 0xd0, 0xd2]);
                self.group(size, &[], &[how | low], n, false);
                if how == 0xc0 {
                    self.immediate(1);
                }
            }
            // SHLD and SHRD, also by more than a word has, where the manuals leave all of it open.
            21 => {
                let op = self.r.pick(&[0xa4, 0xa5, 0xac, 0xad]);
                self.two(wide, &[], &[0x0f, op], false, false);
                if op & 1 == 0 {
                    self.immediate(1);
                }
            }
            // BT and friends.
            22 => {
                let locked = self.r.one_in(5);
                let n = 4 + self.r.below(if locked { 3 } else { 4 }) as u8 + u8::from(locked);
                if self.r.one_in(2) {
                    if locked {
                        let rm = self.memory(wide, false, true);
                        self.put(wide, &[0xf0], &[0x0f, 0xba], n, rm, false);
                    } else {
                        self.group(wide, &[], &[0x0f, 0xba], n, false);
                    }
                    self.immediate(1);
                } else {
                    let op = [0xa3, 0xab, 0xb3, 0xbb][usize::from(n - 4)];
                    if locked {
                        let rm = self.memory(wide, false, true);
                        self.put(wide, &[0xf0], &[0x0f, op], 12, rm, false);
                    } else if self.r.one_in(2) {
                        let rm = self.memory(wide, false, true);
                        self.put(wide, &[], &[0x0f, op], 12, rm, false);
                    } else {
                        let reg = self.register(8, false);
                        let rm = Rm::Reg(self.register(8, false));
                        self.put(wide, &[], &[0x0f, op], reg, rm, false);
                    }
                }
            }
            // BSF, BSR, TZCNT, LZCNT, POPCNT.
            23 => {
                let (prefix, op): (&[u8], u8) =
                    self.r.pick(&[(&[], 0xbc), (&[], 0xbd), (&[0xf3], 0xbc), (&[0xf3], 0xbd), (&[0xf3], 0xb8)]);
                let reg = self.register(8, false);
                let rm = self.operand(wide, false, false);
                self.put(wide, prefix, &[0x0f, op], reg, rm, false);
            }
            24 => {
                let n = self.r.pick(&[0, 1, 2, 3, 6, 7]);
                self.plain_prefixes(wide);
                self.code.extend([0x0f, 0xc8 + n]);
            }
            // XADD and CMPXCHG, sometimes locked; XCHG with memory.
            25 | 26 => {
                let op = self.r.pick(&[0xb0, 0xc0]);
                if self.r.one_in(3) {
                    let reg = self.register(size, false);
                    let rm = self.memory(size, false, true);
                    self.put(size, &[0xf0], &[0x0f, op | low], reg, rm, false);
                } else {
                    self.two(size, &[], &[0x0f, op | low], true, false);
                }
            }
            // CMOVcc and SETcc.
            27..=29 => {
                let cc = self.r.below(16) as u8;
                if self.r.one_in(2) {
                    let reg = self.register(8, false);
                    let rm = self.operand(wide, false, false);
                    self.put(wide, &[], &[0x0f, 0x40 + cc], reg, rm, false);
                } else {
                    self.group(1, &[], &[0x0f, 0x90 + cc], 0, false);
                }
            }
            // LEA, with every form of address.
            30 => {
                let md = self.r.below(3) as u8;
                let rm = self.r.pick(&[0, 1, 2, 3, 4, 5, 6, 7]);
                let reg = self.register(8, false);
                if self.r.one_in(3) {
                    self.code.push(0x67);
                }
                if wide == 2 {
                    self.code.push(0x66);
                }
                let rex = 0x40 | u8::from(wide == 8) << 3 | (reg >> 3) << 2 | (self.r.below(4) as u8);
                self.code.extend([rex, 0x8d, md << 6 | (reg & 7) << 3 | rm]);
                let mut base = rm;
                if rm == 4 {
                    let sib = self.r.next() as u8;
                    self.code.push(sib);
                    base = sib & 7;
                }
                let displacement = match md {
                    1 => 1,
                    2 => 4,
                    _ if base == 5 => 4,
                    _ => 0,
                };
                self.code.extend_from_slice(&self.r.next().to_le_bytes()[..displacement]);
            }
            // The accumulator's and flags' own.
            31 | 32 => {
                let op = self.r.pick(&[0x98, 0x99, 0x9e, 0x9f, 0xf5, 0xf8, 0xf9, 0xfc, 0xfd, 0x90]);
                if matches!(op, 0x98 | 0x99) {
                    self.plain_prefixes(wide);
                }
                self.code.push(op);
            }
            // The stack.
            33..=36 if !self.left => match self.r.below(6) {
                0 => {
                    let n = self.r.below(8) as u8;
                    self.idle_prefix();
                    if self.r.one_in(8) {
                        self.code.push(0x66);
                    }
                    if self.r.one_in(2) {
                        self.code.push(0x41);
                    }
                    self.code.push(0x50 + n);
                }
                1 => {
                    // Never into RSP or RBP, nor R12 to R14.
                    let n = self.r.pick(&WRITTEN);
                    self.idle_prefix();
                    if n >= 8 {
                        self.code.push(0x41);
                    }
                    self.code.push(0x58 + (n & 7));
                }
                2 => {
                    if self.r.one_in(2) {
                        self.code.push(0x68);
                        self.immediate(4);
                    } else {
                        self.code.push(0x6a);
                        self.immediate(1);
                    }
                }
                3 => {
                    let rm = self.memory(8, false, true);
                    self.put(4, &[], &[0xff], 6, rm, false);
                }
                4 => {
                    let rm = self.memory(8, false, true);
                    self.put(4, &[], &[0x8f], 0, rm, false);
                }
                _ => {
                    if self.r.one_in(4) {
                        self.idle_prefix();
                        self.code.push(0xc9);
                        self.left = true;
                    } else if self.r.one_in(4) {
                        // PUSH RSP; POP RSP
                        self.code.extend([0x54, 0x5c]);
                    } else {
                        self.code.extend([0x66, 0x6a, self.r.next() as u8, 0x66, 0x59]);
                    }
                }
            },
            // Fences and no-operations.
            37 => {
                let code: &[u8] = self.r.pick(&[
                    &[0x0f, 0xae, 0xf0][..],
                    &[0x0f, 0xae, 0xe8],
                    &[0x0f, 0xae, 0xf8],
                    &[0xf3, 0x0f, 0x1e, 0xfa],
                    &[0x0f, 0x1f, 0x44, 0x00, 0x00],
                    &[0xf3, 0x90],
                ]);
                self.code.extend_from_slice(code);
            }
            // The most common pair.
            _ => {
                let reg = self.register(size, false);
                let rm = self.operand(size, false, false);
                let op = self.r.pick(&[0x39, 0x85, 0x29, 0x01]);
                self.put(size, &[], &[op - 1 + low], reg, rm, false);
            }
        }
    }

    /// What ends a block, or nothing.
    fn ending(&mut self) {
        match self.r.below(8) {
            0..=2 => {
                let cc = self.r.below(16) as u8;
                if self.r.one_in(2) {
                    self.code.extend([0x70 + cc, self.r.next() as u8]);
                } else {
                    self.code.extend([0x0f, 0x80 + cc]);
                    self.immediate(4);
                }
            }
            // To where R12 to R14 point: canonical addresses. Others are tried by `refused_targets`.
            3 => {
                let n = self.r.below(3) as u8;
                let call = self.r.one_in(2) && !self.left;
                self.code.extend([0x41, 0xff, if call { 0xd4 } else { 0xe4 } + n]);
            }
            4 if !self.left => {
                // PUSH R14, then CALL or JMP through it, or RET to it.
                self.code.extend([0x41, 0x56]);
                let way = self.r.below(4);
                if way >= 2 {
                    self.idle_prefix();
                }
                match way {
                    0 => self.code.extend([0xff, 0x14, 0x24]),
                    1 => self.code.extend([0xff, 0x24, 0x24]),
                    2 => self.code.push(0xc3),
                    _ => self.code.extend([0xc2, 8, 0]),
                }
            }
            5 => {
                self.code.push(if self.r.one_in(2) && !self.left { 0xe8 } else { 0xe9 });
                self.immediate(4);
            }
            _ => {}
        }
    }
}

pub fn block(seed: u64, order: Order) -> (Vec<u8>, Start) {
    let mut r = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    r.next();
    let mut gpr = [0; 16];
    for n in WRITTEN {
        gpr[usize::from(n)] = r.value();
    }
    let middle = DATA + REGION as u64 / 2;
    gpr[4] = DATA + 0xc00;
    gpr[5] = middle;
    gpr[14] = middle;
    gpr[13] = 16;
    gpr[12] = r.below(512).wrapping_sub(256);
    let flags = r.next() & (CF | PF | AF | ZF | SF | OF | DF);
    // Small bases, so that a prefixed address stays in the data.
    let (fs, gs) = (r.below(8) * 16, (r.below(8) * 16).wrapping_neg());
    let mut data = vec![0; REGION];
    for chunk in data.chunks_mut(8) {
        chunk.copy_from_slice(&r.value().to_le_bytes());
    }
    let count = 1 + r.below(20);
    let mut g = Generator { r, order, code: Vec::new(), segment: 0, left: false, relative: None };
    for _ in 1..count {
        g.instruction();
        g.finish_relative(fs, gs);
    }
    let before = g.code.len();
    g.ending();
    if g.code.len() == before {
        g.instruction();
        g.finish_relative(fs, gs);
    }
    // A block that the last choices left empty.
    if g.code.is_empty() {
        g.code.push(0x90);
    }
    (g.code, Start { gpr, flags, fs, gs, data })
}
