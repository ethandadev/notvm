//! Random blocks of 1 to 20 instructions of the translated kinds, encoded by hand. Memory is
//! reached only through registers the block never writes, so that every access lands in the data:
//! RBP and R14 point into the middle of it, RSP has its own part, R13 is an index of 16 and R12 a
//! small number for BT. Where ordered instructions would refuse an access, it is aligned. What a
//! string instruction, XLAT or a DIV wants is set up just before it, mostly: some are refused.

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

/// What the reg field of an SSE form names, and what r/m names when it is a register.
#[derive(Clone, Copy)]
enum Reg {
    Xmm,
    General,
    Group(u8),
}

/// What r/m may be.
#[derive(Clone, Copy, PartialEq)]
enum Where {
    Either,
    Register,
    Memory,
}

#[derive(Clone, Copy)]
struct Form {
    prefix: u8,
    opcode: &'static [u8],
    reg: Reg,
    rm: Where,
    other: Reg,
    /// Bytes of a memory operand.
    size: u8,
    store: bool,
    immediate: bool,
    /// REX.W.
    wide: bool,
}

const fn form(prefix: u8, opcode: &'static [u8], size: u8) -> Form {
    let (reg, other) = (Reg::Xmm, Reg::Xmm);
    Form { prefix, opcode, reg, rm: Where::Either, other, size, store: false, immediate: false, wide: false }
}

impl Form {
    const fn register(self) -> Form {
        Form { rm: Where::Register, ..self }
    }
    const fn memory(self) -> Form {
        Form { rm: Where::Memory, ..self }
    }
    const fn store(self) -> Form {
        Form { store: true, ..self }
    }
    const fn imm(self) -> Form {
        Form { immediate: true, ..self }
    }
    const fn wide(self) -> Form {
        Form { wide: true, ..self }
    }
    const fn to_general(self) -> Form {
        Form { reg: Reg::General, ..self }
    }
    const fn general_rm(self) -> Form {
        Form { other: Reg::General, ..self }
    }
    const fn group(self, n: u8) -> Form {
        Form { reg: Reg::Group(n), ..self }
    }
}

macro_rules! integer {
    ($($op:literal)*) => { &[$(form(0x66, &[0x0f, $op], 16)),*] };
}
macro_rules! map38 {
    ($($op:literal $size:literal)*) => { &[$(form(0x66, &[0x0f, 0x38, $op], $size)),*] };
}

const INTEGER: &[Form] = integer!(0x60 0x61 0x62 0x63 0x64 0x65 0x66 0x67 0x68 0x69 0x6a 0x6b 0x6c 0x6d 0x74 0x75
    0x76 0xd1 0xd2 0xd3 0xd4 0xd5 0xd8 0xd9 0xda 0xdb 0xdc 0xdd 0xde 0xdf 0xe0 0xe1 0xe2 0xe3 0xe4 0xe5 0xe8 0xe9
    0xea 0xeb 0xec 0xed 0xee 0xef 0xf1 0xf2 0xf3 0xf4 0xf5 0xf6 0xf8 0xf9 0xfa 0xfb 0xfc 0xfd 0xfe);
const MAP38: &[Form] = map38!(0x00 16 0x01 16 0x02 16 0x03 16 0x04 16 0x05 16 0x06 16 0x07 16 0x08 16 0x09 16 0x0a 16
    0x0b 16 0x17 16 0x1c 16 0x1d 16 0x1e 16 0x20 8 0x21 4 0x22 2 0x23 8 0x24 4 0x25 8 0x28 16 0x29 16 0x2b 16
    0x30 8 0x31 4 0x32 2 0x33 8 0x34 4 0x35 8 0x37 16 0x38 16 0x39 16 0x3a 16 0x3b 16 0x3c 16 0x3d 16 0x3e 16
    0x3f 16 0x40 16);

/// The moves, shuffles and the rest.
const OTHERS: &[Form] = &[
    form(0, &[0x0f, 0x10], 16),
    form(0x66, &[0x0f, 0x10], 16),
    form(0, &[0x0f, 0x11], 16).store(),
    form(0x66, &[0x0f, 0x11], 16).store(),
    form(0xf3, &[0x0f, 0x10], 4),
    form(0xf3, &[0x0f, 0x11], 4).store(),
    form(0xf2, &[0x0f, 0x10], 8),
    form(0xf2, &[0x0f, 0x11], 8).store(),
    form(0, &[0x0f, 0x12], 8),
    form(0x66, &[0x0f, 0x12], 8).memory(),
    form(0xf3, &[0x0f, 0x12], 16),
    form(0xf2, &[0x0f, 0x12], 8),
    form(0, &[0x0f, 0x13], 8).memory().store(),
    form(0x66, &[0x0f, 0x13], 8).memory().store(),
    form(0, &[0x0f, 0x14], 16),
    form(0x66, &[0x0f, 0x14], 16),
    form(0, &[0x0f, 0x15], 16),
    form(0x66, &[0x0f, 0x15], 16),
    form(0, &[0x0f, 0x16], 8),
    form(0x66, &[0x0f, 0x16], 8).memory(),
    form(0xf3, &[0x0f, 0x16], 16),
    form(0, &[0x0f, 0x17], 8).memory().store(),
    form(0x66, &[0x0f, 0x17], 8).memory().store(),
    form(0, &[0x0f, 0x28], 16),
    form(0x66, &[0x0f, 0x28], 16),
    form(0, &[0x0f, 0x29], 16).store(),
    form(0x66, &[0x0f, 0x29], 16).store(),
    form(0, &[0x0f, 0x2b], 16).memory().store(),
    form(0, &[0x0f, 0x50], 16).register().to_general(),
    form(0x66, &[0x0f, 0x50], 16).register().to_general(),
    form(0, &[0x0f, 0x54], 16),
    form(0, &[0x0f, 0x55], 16),
    form(0x66, &[0x0f, 0x54], 16),
    form(0x66, &[0x0f, 0x55], 16),
    form(0, &[0x0f, 0x56], 16),
    form(0, &[0x0f, 0x57], 16),
    form(0x66, &[0x0f, 0x2b], 16).memory().store(),
    form(0x66, &[0x0f, 0x56], 16),
    form(0x66, &[0x0f, 0x57], 16),
    form(0x66, &[0x0f, 0x6e], 4).general_rm(),
    form(0x66, &[0x0f, 0x6e], 8).general_rm().wide(),
    form(0x66, &[0x0f, 0x6f], 16),
    form(0xf3, &[0x0f, 0x6f], 16),
    form(0x66, &[0x0f, 0x70], 16).imm(),
    form(0xf3, &[0x0f, 0x70], 16).imm(),
    form(0xf2, &[0x0f, 0x70], 16).imm(),
    form(0x66, &[0x0f, 0x71], 16).register().group(2).imm(),
    form(0x66, &[0x0f, 0x71], 16).register().group(4).imm(),
    form(0x66, &[0x0f, 0x71], 16).register().group(6).imm(),
    form(0x66, &[0x0f, 0x72], 16).register().group(2).imm(),
    form(0x66, &[0x0f, 0x72], 16).register().group(4).imm(),
    form(0x66, &[0x0f, 0x72], 16).register().group(6).imm(),
    form(0x66, &[0x0f, 0x73], 16).register().group(2).imm(),
    form(0x66, &[0x0f, 0x73], 16).register().group(3).imm(),
    form(0x66, &[0x0f, 0x73], 16).register().group(6).imm(),
    form(0x66, &[0x0f, 0x73], 16).register().group(7).imm(),
    form(0x66, &[0x0f, 0x7e], 4).general_rm().store(),
    form(0x66, &[0x0f, 0x7e], 8).general_rm().store().wide(),
    form(0xf3, &[0x0f, 0x7e], 8),
    form(0x66, &[0x0f, 0x7f], 16).store(),
    form(0xf3, &[0x0f, 0x7f], 16).store(),
    form(0, &[0x0f, 0xc6], 16).imm(),
    form(0x66, &[0x0f, 0xc6], 16).imm(),
    form(0x66, &[0x0f, 0xc4], 2).general_rm().imm(),
    form(0x66, &[0x0f, 0xc5], 16).register().to_general().imm(),
    form(0x66, &[0x0f, 0xd6], 8).store(),
    form(0x66, &[0x0f, 0xd7], 16).register().to_general(),
    form(0x66, &[0x0f, 0xe7], 16).memory().store(),
    form(0xf2, &[0x0f, 0xf0], 16).memory(),
    form(0x66, &[0x0f, 0x38, 0x2a], 16).memory(),
    form(0x66, &[0x0f, 0x3a, 0x0e], 16).imm(),
    form(0x66, &[0x0f, 0x3a, 0x0f], 16).imm(),
    form(0x66, &[0x0f, 0x3a, 0x14], 1).general_rm().store().imm(),
    form(0x66, &[0x0f, 0x3a, 0x15], 2).general_rm().store().imm(),
    form(0x66, &[0x0f, 0x3a, 0x16], 4).general_rm().store().imm(),
    form(0x66, &[0x0f, 0x3a, 0x16], 8).general_rm().store().imm().wide(),
    form(0x66, &[0x0f, 0x3a, 0x17], 4).general_rm().store().imm(),
    form(0x66, &[0x0f, 0x3a, 0x20], 1).general_rm().imm(),
    form(0x66, &[0x0f, 0x3a, 0x22], 4).general_rm().imm(),
    form(0x66, &[0x0f, 0x3a, 0x22], 8).general_rm().imm().wide(),
];

struct Generator {
    r: Random,
    order: Order,
    code: Vec<u8>,
    /// The segment prefix of the next memory operand.
    segment: u8,
    /// The stack and RBP are spent, after a LEAVE.
    left: bool,
    /// Where a RIP-relative displacement waits for its instruction's end, its target, and the
    /// segment prefix it has.
    relative: Option<(usize, u64, u8)>,
    /// The bases of FS and GS.
    bases: (u64, u64),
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
                self.relative = Some((self.code.len(), at, segment));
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
    fn finish_relative(&mut self) {
        let Some((field, at, segment)) = self.relative.take() else { return };
        let base = match segment {
            0x64 => self.bases.0,
            0x65 => self.bases.1,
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
        match self.r.below(64) {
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
            40..=55 => self.sse(),
            56 | 57 => self.divide(size),
            58 | 59 => self.string(size),
            // PUSHF, XLAT and ENTER.
            60 => match self.r.below(3) {
                0 if !self.left => {
                    if self.r.one_in(8) {
                        self.code.push(0x66);
                    }
                    self.code.push(0x9c);
                }
                1 => {
                    self.point(3);
                    self.code.push(0xd7);
                }
                _ if !self.left => {
                    let frame = self.r.below(9) as u8 * 8;
                    self.code.extend([0xc8, frame, 0, 0]);
                    // RBP has moved.
                    self.left = true;
                }
                _ => self.code.push(0x90),
            },
            61 => self.compare_pair(),
            // The most common pair.
            _ => {
                let reg = self.register(size, false);
                let rm = self.operand(size, false, false);
                let op = self.r.pick(&[0x39, 0x85, 0x29, 0x01]);
                self.put(size, &[], &[op - 1 + low], reg, rm, false);
            }
        }
    }

    /// LEA of an address near the middle of the data into register `n`.
    fn point(&mut self, n: u8) {
        let disp = self.r.below(16) as u8 * 8;
        self.code.extend([0x49, 0x8d, 0x46 | n << 3, disp.wrapping_sub(64)]);
    }

    fn divide(&mut self, size: u8) {
        let signed = self.r.one_in(2);
        let high = size == 1 && self.r.one_in(3);
        let rm = self.operand(size, high, false);
        if !self.r.one_in(8) {
            // A dividend of the divisor's size, so that the quotient mostly fits.
            match (size, signed) {
                (1, true) => self.code.extend([0x66, 0x0f, 0xbe, 0xc0]),
                (1, false) => self.code.extend([0x0f, 0xb6, 0xc0]),
                (_, true) => {
                    self.plain_prefixes(size);
                    self.code.push(0x99);
                }
                _ => self.code.extend([0x31, 0xd2]),
            }
        }
        if let Rm::Reg(n) = rm {
            if self.r.one_in(2) {
                // OR with 1, so that it is not zero.
                self.put(size, &[], &[if size == 1 { 0x80 } else { 0x83 }], 1, Rm::Reg(n), high);
                self.code.push(1);
            }
        }
        self.put(size, &[], &[0xf6 | u8::from(size != 1)], if signed { 7 } else { 6 }, rm, high);
    }

    fn string(&mut self, size: u8) {
        let op = self.r.pick(&[0xa4, 0xa6, 0xaa, 0xac, 0xae]) | u8::from(size != 1);
        self.point(6);
        self.point(7);
        if self.r.one_in(6) {
            let segment = self.r.pick(&[0x64, 0x65]);
            self.code.push(segment);
        }
        self.plain_prefixes(size);
        self.code.push(op);
    }

    /// CMPXCHG8B and 16B, half the time with what memory has in rDX:rAX.
    fn compare_pair(&mut self) {
        let half: u8 = self.r.pick(&[4, 8]);
        let locked = self.r.one_in(2);
        let mut rm = self.memory(if half == 8 { 16 } else { 8 }, false, true);
        // RSP may be off by two after a 16-bit PUSH: the eight bytes would cross 16, which the
        // interpreter, reading them in two halves, does not see.
        while half == 4 && locked && matches!(rm, Rm::Mem { base: 4, .. }) {
            self.segment = 0;
            rm = self.memory(8, false, true);
        }
        let segment = self.segment;
        if self.r.one_in(2) {
            let second = match rm {
                Rm::Mem { base, index, disp } => Rm::Mem { base, index, disp: disp + i32::from(half) },
                Rm::Rip(at) => Rm::Rip(at + u64::from(half)),
                Rm::Reg(n) => Rm::Reg(n),
            };
            for (reg, from) in [(0, rm), (2, second)] {
                self.segment = segment;
                self.put(half, &[], &[0x8b], reg, from, false);
                self.finish_relative();
            }
        }
        self.segment = segment;
        let prefix: &[u8] = if locked { &[0xf0] } else { &[] };
        self.put(half, prefix, &[0x0f, 0xc7], 1, rm, false);
    }

    /// One SSE instruction of those that are translated.
    fn sse(&mut self) {
        let table = self.r.pick(&[INTEGER, MAP38, OTHERS, OTHERS]);
        let form = self.r.pick(table);
        let memory = match form.rm {
            Where::Register => false,
            Where::Memory => true,
            _ => self.r.one_in(3),
        };
        // 16 bytes cannot be stored by ordered instructions.
        let memory = memory && !(self.order == Order::Acquire && form.store && form.size == 16);
        if !memory && form.rm == Where::Memory {
            return self.code.push(0x90);
        }
        let reg = match form.reg {
            Reg::Xmm => self.r.below(16) as u8,
            Reg::General => self.r.pick(&WRITTEN),
            Reg::Group(n) => n,
        };
        let rm = if memory {
            // Now and then off its boundary, which the older forms refuse.
            let aligned = !self.r.one_in(16);
            self.memory(form.size, false, aligned)
        } else {
            Rm::Reg(match form.other {
                Reg::Xmm => self.r.below(16) as u8,
                _ => self.r.pick(&WRITTEN),
            })
        };
        let prefix: &[u8] = match form.prefix {
            0 => &[],
            0x66 => &[0x66],
            0xf3 => &[0xf3],
            _ => &[0xf2],
        };
        self.put(if form.wide { 8 } else { 4 }, prefix, form.opcode, reg, rm, false);
        if form.immediate {
            // Mostly small: shifts by more than an element has are all alike.
            let v = if self.r.one_in(2) { self.r.below(20) } else { self.r.below(256) };
            self.code.push(v as u8);
        }
    }

    /// What ends a block, or nothing.
    fn ending(&mut self) {
        match self.r.below(9) {
            // LOOP and JCXZ, also by ECX.
            8 => {
                self.idle_prefix();
                let op = 0xe0 + self.r.below(4) as u8;
                self.code.extend([op, self.r.next() as u8]);
            }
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
    let mut xmm = [0u128; 16];
    for n in 0..16 {
        xmm[n] = if n > 0 && r.one_in(6) {
            xmm[r.below(n as u64) as usize]
        } else {
            u128::from(r.value()) | u128::from(r.value()) << 64
        };
    }
    let count = 1 + r.below(20);
    let mut g = Generator { r, order, code: Vec::new(), segment: 0, left: false, relative: None, bases: (fs, gs) };
    for _ in 1..count {
        g.instruction();
        g.finish_relative();
    }
    let before = g.code.len();
    g.ending();
    if g.code.len() == before {
        g.instruction();
        g.finish_relative();
    }
    // A block that the last choices left empty.
    if g.code.is_empty() {
        g.code.push(0x90);
    }
    (g.code, Start { gpr, flags, fs, gs, data, xmm })
}
