//! Random cases: every form the decoder has, on registers, memory and MXCSR that are often at an
//! edge. Nothing here may fault, since the processor that records them is not caught doing so: every
//! exception stays masked and aligned operands are aligned.

use notvm_x86::decode::sse::V;
use notvm_x86::flags::STATUS;

use super::{decode, Case, Insn, Mode, Operand, State, WINDOW};

pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    /// A float of `fraction` and `exponent` bits: each kind of special value often, and numbers
    /// whose sums, products and quotients need rounding, overflow or underflow.
    fn float(&mut self, exponent: u32, fraction: u32) -> u64 {
        let top = (1u64 << exponent) - 1;
        let bias = top >> 1;
        let fraction_mask = (1u64 << fraction) - 1;
        let sign = self.below(2) << (exponent + fraction);
        let any = self.next() & fraction_mask;
        // Few bits make exact results and ties.
        let sparse = (1 << self.below(fraction.into())) | (self.below(2) << self.below(fraction.into()));
        let f = match self.below(4) {
            0 => sparse,
            1 => fraction_mask ^ sparse,
            2 => 0,
            _ => any,
        };
        let e = match self.below(16) {
            0 => return sign,
            1 => return sign | f,
            2 => return sign | top << fraction,
            // A NaN, quiet or signalling.
            3 => return sign | top << fraction | (any | 1),
            4 => 1,
            5 => top - 1,
            6 => bias,
            7 => bias + self.below(70) - 3,
            // Products of two of these are near the bottom of the range.
            8 => bias / 2 + self.below(u64::from(fraction) + 4) - 2,
            9 => bias + bias / 2 + self.below(6) - 3,
            // Near the ends of the integers.
            10 => bias + [31, 32, 63, 64, 15, 16][self.below(6) as usize] - self.below(2),
            11 => self.below(u64::from(fraction) + 3),
            12 => return self.next() & (sign | top << fraction | fraction_mask),
            _ => bias + self.below(24) - 8,
        };
        sign | (e.min(top - 1)) << fraction | f
    }

    fn integer(&mut self, bits: u32) -> u64 {
        let mask = u64::MAX >> (64 - bits);
        match self.below(8) {
            0 => 0,
            1 => mask,
            2 => 1 << (bits - 1),
            3 => mask >> 1,
            4 => self.below(4),
            5 => mask - self.below(4),
            _ => self.next() & mask,
        }
    }

    /// Sixteen bytes read as elements of some one kind.
    pub fn vector(&mut self, kind: Kind) -> u128 {
        let kind = match kind {
            Kind::Any => [Kind::Singles, Kind::Doubles, Kind::Bytes, Kind::Words, Kind::Dwords, Kind::Text]
                [self.below(6) as usize],
            k => k,
        };
        let bits = match kind {
            Kind::Bytes | Kind::Text => 8,
            Kind::Words => 16,
            Kind::Dwords | Kind::Singles => 32,
            _ => 64,
        };
        (0..128 / bits).fold(0, |v, i| {
            let e = match kind {
                Kind::Singles => self.float(8, 23),
                Kind::Doubles => self.float(11, 52),
                // A few letters and now and then an end.
                Kind::Text => [0, b'a', b'b', b'c', b'z', 0x80, 0xff, b'a'][self.below(8) as usize].into(),
                _ => self.integer(bits),
            };
            v | u128::from(e) << (i * bits)
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Any,
    Bytes,
    Words,
    Dwords,
    Text,
    Singles,
    Doubles,
}

/// What an instruction's operands are best filled with.
fn kind(i: &Insn) -> Kind {
    use notvm_x86::decode::sse::Shape;
    use V::*;
    let Some(v) = i.vector else { return Kind::Any };
    match (v.op, v.shape) {
        (Cvtps2pd | Cvtss2sd | Cvtps2pi | Cvttps2pi | Cvtss2si | Cvttss2si | Cvtps2dq | Cvttps2dq, _) => Kind::Singles,
        (Cvtpd2ps | Cvtsd2ss | Cvtpd2pi | Cvttpd2pi | Cvtsd2si | Cvttsd2si | Cvtpd2dq | Cvttpd2dq, _) => Kind::Doubles,
        (_, Shape::Ps | Shape::Ss) => Kind::Singles,
        (_, Shape::Pd | Shape::Sd) => Kind::Doubles,
        (Pcmpestrm | Pcmpestri | Pcmpistrm | Pcmpistri, _) => Kind::Text,
        _ => Kind::Any,
    }
}

/// An encoding without its ModRM: the prefix, REX.W, the map's escape and the opcode, the group
/// where the opcode has one, and whether the address is memory.
#[derive(Clone)]
pub struct Form {
    prefix: Option<u8>,
    wide: bool,
    map: &'static [u8],
    opcode: u8,
    group: Option<u8>,
    memory: bool,
    imm: bool,
}

impl Form {
    /// The bytes with these registers in the ModRM byte and in REX.
    fn encode(&self, reg: u8, rm: u8, displacement: u8, imm: u8) -> Vec<u8> {
        let mut code = Vec::new();
        code.extend(self.prefix);
        let reg = self.group.unwrap_or(reg);
        let rm = if self.memory { 3 } else { rm };
        let rex = 0x40 | u8::from(self.wide) << 3 | (reg >> 3) << 2 | rm >> 3;
        if rex != 0x40 {
            code.push(rex);
        }
        code.extend_from_slice(self.map);
        code.push(self.opcode);
        if self.map == [0x0f] && self.opcode == 0x77 {
            return code;
        }
        if self.memory {
            if displacement == 0 {
                code.push((reg & 7) << 3 | 3);
            } else {
                code.extend([0x40 | (reg & 7) << 3 | 3, displacement]);
            }
        } else {
            code.push(0xc0 | (reg & 7) << 3 | rm & 7);
        }
        if self.imm {
            code.push(imm);
        }
        code
    }

    pub fn decoded(&self) -> Option<Insn> {
        let code = self.encode(1, 2, 0, 0);
        decode(&code, Mode::Long64).ok().filter(|i| i.vector.is_some() && usize::from(i.len) == code.len())
    }
}

/// Every form that the decoder knows, each once.
pub fn forms() -> Vec<Form> {
    let mut all = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for map in [&[0x0f][..], &[0x0f, 0x38], &[0x0f, 0x3a]] {
        for opcode in 0..=255 {
            if map.len() == 1 && matches!(opcode, 0x38 | 0x3a) {
                continue;
            }
            let grouped = map.len() == 1 && matches!(opcode, 0x18 | 0x71..=0x73 | 0xae);
            for group in 0..if grouped { 8 } else { 1 } {
                for prefix in [None, Some(0x66), Some(0xf3), Some(0xf2)] {
                    for memory in [false, true] {
                        for wide in [false, true] {
                            let imm = map.len() == 2 && map[1] == 0x3a
                                || map.len() == 1 && matches!(opcode, 0x70..=0x73 | 0xc2 | 0xc4..=0xc6);
                            let group = grouped.then_some(group);
                            let form = Form { prefix, wide, map, opcode, group, memory, imm };
                            let Some(i) = form.decoded() else { continue };
                            // REX.W that changes nothing is not another form.
                            let what = (i.vector.map(|v| v.name()), shapes(&i), opcode, memory, map.len(), map.get(1));
                            if seen.insert(format!("{what:?}")) {
                                all.push(form);
                            }
                        }
                    }
                }
            }
        }
    }
    all
}

/// The operands without their registers.
fn shapes(i: &Insn) -> [(u8, u8); 3] {
    i.operands.map(|o| match o {
        Operand::Xmm(_) => (1, 0),
        Operand::Mmx(_) => (2, 0),
        Operand::Reg { size, .. } => (3, size),
        Operand::High(_) => (4, 0),
        Operand::Mem { size, .. } => (5, size),
        Operand::Imm(_) => (6, 0),
        _ => (0, 0),
    })
}

/// What has no result to record, or one that is not in the registers kept here.
fn unrecorded(v: V) -> bool {
    use V::*;
    matches!(
        v,
        Fxsave
            | Fxrstor
            | Lfence
            | Mfence
            | Sfence
            | Clflush
            | Emms
            | Prefetchnta
            | Prefetcht0
            | Prefetcht1
            | Prefetcht2
    )
}

/// Whether memory need not be aligned.
fn any_address(v: V) -> bool {
    use V::*;
    matches!(v, Movu | Movdqu | Lddqu | Pcmpestrm | Pcmpestri | Pcmpistrm | Pcmpistri)
}

/// Whether the registers an instruction names are ones that are kept.
fn kept(i: &Insn) -> bool {
    i.operands.iter().all(|o| match *o {
        Operand::Xmm(n) => matches!(n, 0..=2 | 8),
        Operand::Mmx(n) => n < 2,
        Operand::Reg { n, .. } => n < 3,
        Operand::High(n) => n < 3,
        _ => true,
    })
}

fn case(r: &mut Random, form: &Form) -> Case {
    let (code, insn) = loop {
        let (reg, rm) = (r.below(3) as u8, r.below(3) as u8);
        let high = |r: &mut Random| if r.one_in(5) { 8 } else { 0 };
        let (reg, rm) = (reg | high(r), rm | high(r));
        // REX.R and REX.B take registers 0 to 2 to 8 to 10, of which only XMM8 is kept.
        let (reg, rm) = (if reg > 8 { 8 } else { reg }, if rm > 8 { 8 } else { rm });
        let displacement = if r.one_in(2) { 16 } else { 0 };
        let mut imm = r.next() as u8;
        // Rosetta 2 reads five bits of CMPPS's predicate where the manual has three, so the two that
        // would differ stay zero. tests/sse_manual.rs holds the manual's rule.
        if form.map == [0x0f] && form.opcode == 0xc2 {
            imm &= 0xe7;
        }
        let code = form.encode(reg, rm, displacement, imm);
        let i = decode(&code, Mode::Long64).expect("a whole instruction");
        if kept(&i) {
            break (code, i);
        }
    };
    let v = insn.vector.expect("a form").op;
    let mut code = code;
    // Misaligned where that is allowed: move the displacement.
    if form.memory && any_address(v) && r.one_in(2) {
        let by = r.below(17) as u8;
        code = form.encode(register_in(&insn, 0), 3, by, code[code.len() - 1]);
        if !form.imm {
            code.truncate(usize::from(decode(&code, Mode::Long64).expect("a whole instruction").len));
        }
    }
    let insn = decode(&code, Mode::Long64).expect("a whole instruction");

    let kind = kind(&insn);
    let mut s = State { xmm: [0; 4], mm: [0; 2], gpr: [0; 3], mxcsr: 0x1f80, flags: 0, mem: [0; WINDOW] };
    s.mxcsr |= (r.below(4) as u32) << 13;
    if r.one_in(5) {
        s.mxcsr |= 1 << 6;
    }
    if r.one_in(5) {
        s.mxcsr |= 1 << 15;
    }
    if r.one_in(8) {
        s.mxcsr |= r.below(64) as u32;
    }
    s.flags = r.next() as u32 & STATUS as u32;
    // Only what the instruction reads or writes is filled, which keeps the file small.
    let mut first = None;
    for o in insn.operands {
        // Now and then the second operand is like the first, so that equals happen.
        let value = |r: &mut Random, first: &mut Option<u128>| {
            let fresh = r.vector(kind);
            match *first {
                Some(f) if r.one_in(6) => f,
                Some(f) if r.one_in(5) => {
                    let part = u128::from(u32::MAX) << (32 * r.below(4));
                    f & part | fresh & !part
                }
                _ => {
                    first.get_or_insert(fresh);
                    fresh
                }
            }
        };
        match o {
            Operand::Xmm(n) => s.xmm[if n == 8 { 3 } else { usize::from(n) }] = value(r, &mut first),
            Operand::Mmx(n) => s.mm[usize::from(n)] = value(r, &mut first) as u64,
            Operand::Reg { n, .. } => s.gpr[usize::from(n)] = scalar(r, v),
            Operand::High(n) => s.gpr[usize::from(n)] = r.next(),
            Operand::Mem { .. } => {
                let low = value(r, &mut first).to_le_bytes();
                let high = r.vector(kind).to_le_bytes();
                // The operand starts where the address points; fill on from there.
                let from = usize::from(displacement_of(&insn));
                for (i, b) in low.iter().chain(&high).enumerate() {
                    s.mem[(from + i) % WINDOW] = *b;
                }
            }
            _ => {}
        }
    }
    use V::*;
    match v {
        // The count of a shift is mostly small enough to leave something.
        Psrlw | Psrld | Psrlq | Psraw | Psrad | Psllw | Pslld | Psllq if !r.one_in(4) => {
            let count = u128::from(r.below(70));
            match insn.operands[1] {
                Operand::Xmm(n) => s.xmm[if n == 8 { 3 } else { usize::from(n) }] = count,
                Operand::Mmx(n) => s.mm[usize::from(n)] = count as u64,
                Operand::Mem { .. } => {
                    let from = usize::from(displacement_of(&insn));
                    s.mem[from..from + 8].copy_from_slice(&(count as u64).to_le_bytes());
                }
                _ => {}
            }
        }
        // MXCSR must stay one that is allowed, with every exception masked.
        Ldmxcsr => {
            let from = usize::from(displacement_of(&insn));
            let value = (r.next() as u32 & 0xffff) | 0x1f80;
            s.mem[from..from + 4].copy_from_slice(&value.to_le_bytes());
        }
        Pcmpestrm | Pcmpestri => {
            for n in [0, 2] {
                s.gpr[n] = match r.below(4) {
                    0 => r.next(),
                    1 => 0u64.wrapping_sub(r.below(20)),
                    _ => r.below(20),
                };
            }
        }
        // Where the mask's bytes are stored.
        Maskmovq | Maskmovdqu => {
            for b in &mut s.mem {
                *b = r.next() as u8;
            }
        }
        _ => {}
    }
    Case { code, state: s }
}

/// A general register as a source: often the ends of the integers and numbers to round.
fn scalar(r: &mut Random, v: V) -> u64 {
    let bits = [8, 16, 32, 64][r.below(4) as usize];
    match v {
        V::Cvtsi2ss | V::Cvtsi2sd if r.one_in(2) => (1u64 << r.below(64)).wrapping_add(r.below(5)).wrapping_sub(2),
        _ => r.integer(bits),
    }
}

fn register_in(i: &Insn, operand: usize) -> u8 {
    let n = |o: Operand| match o {
        Operand::Xmm(n) | Operand::Mmx(n) | Operand::Reg { n, .. } => Some(n),
        _ => None,
    };
    n(i.operands[operand]).or_else(|| n(i.operands[1])).unwrap_or(0)
}

fn displacement_of(i: &Insn) -> u8 {
    i.operands
        .iter()
        .find_map(|o| match o {
            Operand::Mem { at, .. } => Some(at.disp as u8),
            _ => None,
        })
        .unwrap_or(0)
}

/// `count` cases of every form.
pub fn generate(seed: u64, count: usize) -> Vec<Case> {
    let mut r = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut all = Vec::new();
    for form in forms() {
        if unrecorded(form.decoded().expect("a form").vector.expect("a form").op) {
            continue;
        }
        // A shift by an immediate has less to vary; arithmetic of floats has most.
        for _ in 0..count {
            all.push(case(&mut r, &form));
        }
    }
    all
}
