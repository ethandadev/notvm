//! The x87 unit: its registers, and FWAIT and D8 to DF.
//!
//! An instruction works on a copy of the unit, which replaces it once every memory access has
//! succeeded. With CR0.NE clear a pending unmasked exception is not raised: the PC's way through
//! IRQ 13 is not modelled. Alignment checks (#AC) are not made.

use super::{Done, Step, Stop};
use crate::decode::x87::{x87, Binary, Function, Place, X87Op};
use crate::f80::{self, Arg, Class, Env, Order, Rounding, Trig, F80};
use crate::flags::{self, AF, CF, OF, PF, SF, ZF};
use crate::insn::{MemRef, Op, Operand};
use crate::state::{Access, Fault, Mode, CS, RAX};

/// The status word's bits, beside the exceptions of [`f80`].
pub const STACK_FAULT: u16 = 1 << 6;
pub const SUMMARY: u16 = 1 << 7;
pub const C0: u16 = 1 << 8;
pub const C1: u16 = 1 << 9;
pub const C2: u16 = 1 << 10;
pub const C3: u16 = 1 << 14;
pub const BUSY: u16 = 1 << 15;
const TOP: u16 = 7 << 11;

const CR0_MP: u64 = 1 << 1;
const CR0_EM: u64 = 1 << 2;
const CR0_TS: u64 = 1 << 3;
const CR0_NE: u64 = 1 << 5;

/// The x87 unit's state. The registers are kept by number, R0 to R7; ST0 is R[TOP].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct X87 {
    pub control: u16,
    /// Without ES and B, which follow from the exceptions and masks.
    status: u16,
    pub registers: [F80; 8],
    /// Which of R0 to R7 are empty, a bit each.
    pub empty: u8,
    /// FIP and FCS, FDP and FDS, and FOP: where the last instruction and its operand were.
    pub instruction: u64,
    pub instruction_selector: u16,
    pub data: u64,
    pub data_selector: u16,
    pub opcode: u16,
}

impl Default for X87 {
    /// As FNINIT leaves it.
    fn default() -> X87 {
        X87 {
            control: 0x37f,
            status: 0,
            registers: [F80::ZERO; 8],
            empty: 0xff,
            instruction: 0,
            instruction_selector: 0,
            data: 0,
            data_selector: 0,
            opcode: 0,
        }
    }
}

impl X87 {
    pub fn top(&self) -> usize {
        usize::from(self.status >> 11 & 7)
    }

    fn set_top(&mut self, top: usize) {
        self.status = self.status & !TOP | (top as u16 & 7) << 11;
    }

    /// R's number for ST(i).
    pub fn physical(&self, i: u8) -> usize {
        (self.top() + usize::from(i)) & 7
    }

    /// ST(i), or `None` when it is empty.
    pub fn st(&self, i: u8) -> Option<F80> {
        let n = self.physical(i);
        (self.empty & 1 << n == 0).then_some(self.registers[n])
    }

    /// Put a value in ST(i), which is then full.
    pub fn set_st(&mut self, i: u8, v: F80) {
        let n = self.physical(i);
        self.registers[n] = v;
        self.empty &= !(1 << n);
    }

    pub fn free(&mut self, i: u8) {
        self.empty |= 1 << self.physical(i);
    }

    pub fn pop(&mut self) {
        self.free(0);
        self.set_top(self.top() + 1);
    }

    /// An exception is flagged and not masked.
    pub fn pending(&self) -> bool {
        self.status & !self.control & f80::EXCEPTIONS != 0
    }

    pub fn status_word(&self) -> u16 {
        self.status | if self.pending() { SUMMARY | BUSY } else { 0 }
    }

    pub fn set_status_word(&mut self, v: u16) {
        self.status = v & !(SUMMARY | BUSY);
    }

    pub fn set_control_word(&mut self, v: u16) {
        // Bit 6 reads as one; 7 and 13 to 15 as zero.
        self.control = v & 0x1f3f | 0x40;
    }

    /// The tag word: two bits for each of R0 to R7, saying what is in it.
    pub fn tag_word(&self) -> u16 {
        (0..8).fold(0, |word, n| {
            let tag = if self.empty & 1 << n != 0 {
                3
            } else {
                match self.registers[n].class() {
                    Class::Zero => 1,
                    Class::Finite { .. } if !self.registers[n].is_denormal() => 0,
                    _ => 2,
                }
            };
            word | tag << (2 * n)
        })
    }

    /// Only "empty or not" is taken from a tag word.
    pub fn set_tag_word(&mut self, word: u16) {
        self.empty = (0..8).filter(|n| word >> (2 * n) & 3 == 3).fold(0, |m, n| m | 1 << n);
    }

    fn condition(&mut self, which: u16, value: u16) {
        self.status = self.status & !which | value & which;
    }
}

/// One instruction's view of the unit: the copy it changes, and what it raises.
struct Unit {
    x: X87,
    env: Env,
}

impl Unit {
    /// An unmasked exception stops the instruction before it writes anything.
    fn blocked(&self) -> bool {
        self.env.flags & !self.env.masks & f80::BEFORE != 0
    }

    /// Reading an empty register: invalid, and the value stands for what was not there.
    fn underflow(&mut self) -> F80 {
        self.x.status |= STACK_FAULT;
        self.env.invalid()
    }

    fn register(&mut self, i: u8) -> Option<F80> {
        let v = self.x.st(i);
        if v.is_none() {
            self.underflow();
        }
        v
    }

    /// Set C1 by the rounding, and leave the other condition bits. An instruction that an
    /// unmasked exception stops computes nothing, so its rounding raises nothing either.
    fn rounded(&mut self) {
        if self.blocked() {
            self.env.flags &= f80::BEFORE;
            self.env.up = false;
        }
        let up = if self.env.up { C1 } else { 0 };
        self.x.condition(C1, up);
    }

    /// Push, unless the register below the top is in use, which is a stack overflow.
    fn push(&mut self, v: F80) {
        let below = self.x.physical(7);
        let mut v = v;
        if self.x.empty & 1 << below == 0 {
            self.x.status |= STACK_FAULT;
            v = self.env.invalid();
            self.x.condition(C1, C1);
        } else {
            self.rounded();
        }
        if !self.blocked() {
            self.x.set_top(below);
            self.x.set_st(0, v);
        }
    }

    /// ST(into) = `a op b`, then pop if asked. `None` for an operand is an empty register.
    fn arithmetic(&mut self, op: Binary, into: u8, a: Option<Arg>, b: Option<Arg>, pop: bool) {
        let env = &mut self.env;
        let r = match (a, b) {
            (Some(a), Some(b)) => match op {
                Binary::Add => f80::add(a, b, env),
                Binary::Mul => f80::mul(a, b, env),
                Binary::Sub => f80::sub(a, b, env),
                Binary::SubReversed => f80::sub(b, a, env),
                Binary::Div => f80::div(a, b, env),
                Binary::DivReversed => f80::div(b, a, env),
            },
            _ => self.underflow(),
        };
        self.rounded();
        if !self.blocked() {
            self.x.set_st(into, r);
            if pop {
                self.x.pop();
            }
        }
    }

    /// Compare ST0 with `b`.
    fn compare(&mut self, b: Option<Arg>, quiet: bool) -> Order {
        let a = self.register(0);
        match (a, b) {
            (Some(a), Some(b)) => f80::compare(a.into(), b, quiet, &mut self.env),
            _ => {
                self.underflow();
                Order::Unordered
            }
        }
    }

    fn set_codes(&mut self, order: Order, pops: u8) {
        self.x.condition(C1, 0);
        if self.blocked() {
            return;
        }
        let codes = match order {
            Order::Greater => 0,
            Order::Less => C0,
            Order::Equal => C3,
            Order::Unordered => C0 | C2 | C3,
        };
        self.x.condition(C0 | C2 | C3, codes);
        for _ in 0..pops {
            self.x.pop();
        }
    }

    fn examine(&mut self) {
        let n = self.x.physical(0);
        let v = self.x.registers[n];
        let codes = if self.x.empty & 1 << n != 0 {
            C3 | C0
        } else {
            match v.class() {
                Class::Unsupported => 0,
                Class::Nan { .. } => C0,
                Class::Infinity => C2 | C0,
                Class::Zero => C3,
                Class::Finite { .. } if v.is_denormal() => C3 | C2,
                Class::Finite { .. } => C2,
            }
        };
        let sign = if v.negative() { C1 } else { 0 };
        self.x.condition(C0 | C1 | C2 | C3, codes | sign);
    }

    fn exchange(&mut self, i: u8) {
        let a = self.register(0);
        let b = self.register(i);
        self.x.condition(C1, 0);
        if !self.blocked() {
            self.x.set_st(0, b.unwrap_or(F80::INDEFINITE));
            self.x.set_st(i, a.unwrap_or(F80::INDEFINITE));
        }
    }

    /// An instruction that gives ST0 and then pushes: FPTAN, FSINCOS and FXTRACT.
    fn two_results(&mut self, function: Function) {
        let a = self.x.st(0);
        let full = self.x.st(7).is_some();
        let (first, second) = match a {
            Some(a) if !full => match function {
                Function::Extract => f80::extract(a.into(), &mut self.env),
                _ => {
                    let which = if function == Function::Tangent { Trig::Tan } else { Trig::SinCos };
                    let Some((first, second)) = f80::trigonometry(a.into(), which, &mut self.env) else {
                        self.x.condition(C1 | C2, C2);
                        return;
                    };
                    // FPTAN pushes 1, or the NaN it answered with.
                    let one = matches!(first.class(), Class::Zero | Class::Finite { .. } | Class::Infinity);
                    (first, if which == Trig::Tan && one { F80::ONE } else { second })
                }
            },
            _ => {
                self.underflow();
                (F80::INDEFINITE, F80::INDEFINITE)
            }
        };
        if function != Function::Extract {
            self.x.condition(C2, 0);
        }
        // Overflow is C1 = 1, underflow C1 = 0.
        if a.is_some() && full {
            self.x.condition(C1, C1);
        } else {
            self.rounded();
        }
        if !self.blocked() {
            self.x.set_st(0, first);
            self.x.set_top(self.x.physical(7));
            self.x.set_st(0, second);
        }
    }

    fn apply(&mut self, function: Function) {
        use Function::*;
        match function {
            Extract | Tangent | SineCosine => self.two_results(function),
            ChangeSign | Absolute | SquareRoot | RoundInteger | Exp2Minus1 | Sine | Cosine => {
                let r = match self.x.st(0) {
                    None => self.underflow(),
                    Some(a) => match function {
                        ChangeSign => a.negated(),
                        Absolute => a.absolute(),
                        SquareRoot => f80::sqrt(a.into(), &mut self.env),
                        RoundInteger => f80::round_integer(a.into(), &mut self.env),
                        Exp2Minus1 => f80::exp2_minus_1(a.into(), &mut self.env),
                        _ => {
                            let which = if function == Sine { Trig::Sin } else { Trig::Cos };
                            let Some((r, _)) = f80::trigonometry(a.into(), which, &mut self.env) else {
                                self.x.condition(C1 | C2, C2);
                                return;
                            };
                            r
                        }
                    },
                };
                if matches!(function, Sine | Cosine) {
                    self.x.condition(C2, 0);
                }
                self.rounded();
                if !self.blocked() {
                    self.x.set_st(0, r);
                }
            }
            Scale | Remainder | RemainderNearest => {
                let (a, b) = (self.register(0), self.register(1));
                let mut codes = None;
                let r = match (a, b) {
                    (Some(a), Some(b)) if function == Scale => f80::scale(a.into(), b.into(), &mut self.env),
                    (Some(a), Some(b)) => {
                        let nearest = function == RemainderNearest;
                        let r = f80::remainder(a.into(), b.into(), nearest, &mut self.env);
                        // The quotient's low bits are Q2 in C0, Q1 in C3 and Q0 in C1.
                        let bit = |n: u32, to: u16| if r.quotient >> n & 1 != 0 { to } else { 0 };
                        let partial = if r.incomplete { C2 } else { 0 };
                        codes = Some(partial | bit(2, C0) | bit(1, C3) | bit(0, C1));
                        r.value
                    }
                    _ => F80::INDEFINITE,
                };
                self.rounded();
                if !self.blocked() {
                    self.x.set_st(0, r);
                    if let Some(codes) = codes {
                        self.x.condition(C0 | C1 | C2 | C3, codes);
                    }
                }
            }
            Arctangent | YLog2X | YLog2XPlus1 => {
                let (x, y) = (self.register(0), self.register(1));
                let env = &mut self.env;
                let r = match (x, y) {
                    (Some(x), Some(y)) => match function {
                        Arctangent => f80::arctangent(y.into(), x.into(), env),
                        YLog2X => f80::y_log2_x(y.into(), x.into(), env),
                        _ => f80::y_log2_x_plus_1(y.into(), x.into(), env),
                    },
                    _ => F80::INDEFINITE,
                };
                self.rounded();
                if !self.blocked() {
                    self.x.set_st(1, r);
                    self.x.pop();
                }
            }
        }
    }

    /// What FST and FIST write, `None` when an unmasked exception keeps memory as it was.
    fn narrowed(&mut self, to: Place, truncate: bool) -> Option<[u8; 10]> {
        let v = match self.x.st(0) {
            Some(v) => v,
            None => self.underflow(),
        };
        let env = &mut self.env;
        let rounding = if truncate { Rounding::Zero } else { env.rounding };
        let mut bytes = [0; 10];
        match to {
            Place::Single => bytes[..4].copy_from_slice(&f80::to_single(v, env).to_le_bytes()),
            Place::Double => bytes[..8].copy_from_slice(&f80::to_double(v, env).to_le_bytes()),
            Place::Extended => bytes = v.to_bytes(),
            Place::Int16 => bytes[..2].copy_from_slice(&f80::to_integer(v, 16, rounding, env).to_le_bytes()[..2]),
            Place::Int32 => bytes[..4].copy_from_slice(&f80::to_integer(v, 32, rounding, env).to_le_bytes()[..4]),
            Place::Int64 => bytes[..8].copy_from_slice(&f80::to_integer(v, 64, rounding, env).to_le_bytes()),
            Place::Bcd => bytes = f80::to_bcd(v, env),
            Place::St(_) => {}
        }
        self.rounded();
        // Unlike a register, memory gets nothing after an unmasked overflow or underflow.
        let stopping = f80::INVALID | f80::DENORMAL | f80::OVERFLOW | f80::UNDERFLOW;
        (self.env.flags & !self.env.masks & stopping == 0).then_some(bytes)
    }
}

/// A memory operand as an extended number.
fn from_memory(place: Place, bytes: &[u8; 10]) -> Arg {
    let mut word = [0; 8];
    word.copy_from_slice(&bytes[..8]);
    let v = u64::from_le_bytes(word);
    match place {
        Place::Single => f80::from_single(v as u32),
        Place::Double => f80::from_double(v),
        Place::Int16 => F80::from_integer((v as i16).into()).into(),
        Place::Int32 => F80::from_integer((v as i32).into()).into(),
        Place::Int64 => F80::from_integer(v as i64).into(),
        Place::Bcd => f80::from_bcd(*bytes).into(),
        // FLD of an extended number and of a register raise nothing.
        Place::Extended | Place::St(_) => Arg { value: F80::from_bytes(*bytes), denormal: false },
    }
}

impl Step<'_> {
    pub(super) fn x87(&mut self) -> Option<Done> {
        match self.insn.op {
            Op::Fwait => Some(self.wait()),
            Op::X87 => Some(self.x87_instruction()),
            _ => None,
        }
    }

    fn wait(&mut self) -> Done {
        if self.cpu.cr0 & (CR0_MP | CR0_TS) == CR0_MP | CR0_TS {
            return Err(Fault::Nm.into());
        }
        self.check_pending()
    }

    fn check_pending(&self) -> Done {
        if self.cpu.x87.pending() && self.cpu.cr0 & CR0_NE != 0 {
            return Err(Fault::Mf.into());
        }
        Ok(())
    }

    fn x87_instruction(&mut self) -> Done {
        let Operand::Imm(fop) = self.insn.operands[1] else {
            return Err(Stop::Unsupported(Op::X87));
        };
        let Some(op) = x87(fop as u16) else {
            return Err(Fault::Ud.into());
        };
        if self.cpu.cr0 & (CR0_EM | CR0_TS) != 0 {
            return Err(Fault::Nm.into());
        }
        if op.waits() {
            self.check_pending()?;
        }
        let memory = match self.insn.operands[0] {
            Operand::Mem { at, size } => Some((at, usize::from(size))),
            _ => None,
        };
        let mut unit = Unit { x: self.cpu.x87.clone(), env: Env::new(self.cpu.x87.control) };
        self.run(&mut unit, op, memory)?;
        let Unit { mut x, env } = unit;
        // The control instructions that replace the status word raise nothing themselves.
        x.status |= env.flags;
        if !op.is_control() {
            x.instruction = self.cpu.rip;
            x.instruction_selector = self.cpu.seg[CS].selector;
            if let Some((at, _)) = memory {
                x.data = self.offset(&at);
                x.data_selector = self.cpu.seg[usize::from(at.seg)].selector;
            }
            // FOP is only kept for an instruction that leaves an unmasked exception.
            if env.flags & !env.masks != 0 {
                x.opcode = fop as u16;
            }
        }
        self.cpu.x87 = x;
        Ok(())
    }

    fn run(&mut self, unit: &mut Unit, op: X87Op, memory: Option<(MemRef, usize)>) -> Done {
        use X87Op::*;
        // The source of arithmetic, compares and loads: a register, or what memory holds.
        let source = |s: &mut Step, unit: &mut Unit, place| -> Result<Option<Arg>, Stop> {
            Ok(match (place, memory) {
                (Place::St(i), _) => unit.register(i).map(Arg::from),
                (_, Some((at, size))) => {
                    let mut bytes = [0; 10];
                    s.read_bytes(at, 0, &mut bytes[..size])?;
                    Some(from_memory(place, &bytes))
                }
                _ => return Err(Fault::Ud.into()),
            })
        };
        match op {
            Arithmetic(op, place) => {
                let b = source(self, unit, place)?;
                let a = unit.register(0).map(Arg::from);
                unit.arithmetic(op, 0, a, b, false);
            }
            ArithmeticTo { op, i, pop } => {
                let a = unit.register(i).map(Arg::from);
                let b = unit.register(0).map(Arg::from);
                unit.arithmetic(op, i, a, b, pop);
            }
            Compare { with, quiet, pops } => {
                let b = source(self, unit, with)?;
                let order = unit.compare(b, quiet);
                unit.set_codes(order, pops);
            }
            CompareFlags { i, quiet, pop } => {
                let b = unit.register(i).map(Arg::from);
                let order = unit.compare(b, quiet);
                unit.x.condition(C1, 0);
                if !unit.blocked() {
                    let set = match order {
                        Order::Greater => 0,
                        Order::Less => CF,
                        Order::Equal => ZF,
                        Order::Unordered => ZF | PF | CF,
                    };
                    flags::put(&mut self.cpu.flags, OF | SF | ZF | AF | PF | CF, set);
                    if pop {
                        unit.x.pop();
                    }
                }
            }
            Test => {
                let order = unit.compare(Some(F80::ZERO.into()), false);
                unit.set_codes(order, 0);
            }
            Examine => unit.examine(),
            Load(place) => {
                let v = match source(self, unit, place)? {
                    // A narrower number is converted, which finds signaling NaNs and denormals.
                    Some(a) if matches!(place, Place::Single | Place::Double) => {
                        let v = f80::nan(a.value, &mut unit.env).unwrap_or(a.value);
                        if !matches!(a.value.class(), Class::Nan { .. }) {
                            unit.env.operand(a);
                        }
                        v
                    }
                    Some(a) => a.value,
                    None => F80::INDEFINITE,
                };
                unit.env.up = false;
                unit.push(v);
            }
            Store { to: Place::St(i), pop, .. } => {
                let v = unit.register(0).unwrap_or(F80::INDEFINITE);
                unit.x.condition(C1, 0);
                if !unit.blocked() {
                    unit.x.set_st(i, v);
                    if pop {
                        unit.x.pop();
                    }
                }
            }
            Store { to, pop, truncate } => {
                let Some((at, size)) = memory else { return Err(Fault::Ud.into()) };
                if let Some(bytes) = unit.narrowed(to, truncate) {
                    self.write_bytes(at, &bytes[..size])?;
                    if pop {
                        unit.x.pop();
                    }
                }
            }
            Exchange(i) => unit.exchange(i),
            Free { i, pop } => {
                unit.x.free(i);
                if pop {
                    unit.x.pop();
                }
            }
            Move { flags, negated, i } => {
                let (a, b) = (unit.register(0), unit.register(i));
                unit.x.condition(C1, 0);
                let moves = (self.cpu.flags & flags != 0) != negated;
                if !unit.blocked() {
                    if a.is_none() || b.is_none() {
                        unit.x.set_st(0, F80::INDEFINITE);
                    } else if let (true, Some(b)) = (moves, b) {
                        unit.x.set_st(0, b);
                    }
                }
            }
            Push(which) => {
                let v = f80::constant(which, &unit.env);
                unit.push(v);
            }
            Apply(function) => unit.apply(function),
            Nop | Ignored => {}
            DecrementTop | IncrementTop => {
                unit.x.set_top(unit.x.top() + if op == DecrementTop { 7 } else { 1 });
                unit.x.condition(C1, 0);
            }
            Initialize => unit.x = X87::default(),
            ClearExceptions => unit.x.status &= !(f80::EXCEPTIONS | STACK_FAULT),
            LoadControl | StoreControl | StoreStatus { ax: false } => {
                let Some((at, _)) = memory else { return Err(Fault::Ud.into()) };
                match op {
                    LoadControl => {
                        let mut bytes = [0; 2];
                        self.read_bytes(at, 0, &mut bytes)?;
                        unit.x.set_control_word(u16::from_le_bytes(bytes));
                    }
                    StoreControl => self.write_bytes(at, &unit.x.control.to_le_bytes())?,
                    _ => self.write_bytes(at, &unit.x.status_word().to_le_bytes())?,
                }
            }
            StoreStatus { ax: true } => self.set_reg(RAX, 2, unit.x.status_word().into()),
            LoadEnvironment | Restore => {
                let Some((at, size)) = memory else { return Err(Fault::Ud.into()) };
                let mut image = [0; 108];
                self.read_bytes(at, 0, &mut image[..size])?;
                let env_size = self.load_environment(&mut unit.x, &image[..size]);
                if op == Restore {
                    for i in 0..8 {
                        let mut bytes = [0; 10];
                        bytes.copy_from_slice(&image[env_size + 10 * usize::from(i)..][..10]);
                        let n = unit.x.physical(i);
                        unit.x.registers[n] = F80::from_bytes(bytes);
                    }
                }
            }
            StoreEnvironment | Save => {
                let Some((at, size)) = memory else { return Err(Fault::Ud.into()) };
                let mut image = [0; 108];
                let env_size = self.store_environment(&unit.x, &mut image);
                if op == Save {
                    for i in 0..8 {
                        let v = unit.x.registers[unit.x.physical(i)];
                        image[env_size + 10 * usize::from(i)..][..10].copy_from_slice(&v.to_bytes());
                    }
                }
                self.write_bytes(at, &image[..size])?;
                if op == Save {
                    unit.x = X87::default();
                } else {
                    unit.x.control |= f80::EXCEPTIONS;
                }
            }
        }
        Ok(())
    }

    /// The environment is seven words: 16 or 32 bits each by the operand size, and in real mode
    /// with linear addresses in place of selectors and offsets. Returns its length.
    fn store_environment(&self, x: &X87, image: &mut [u8; 108]) -> usize {
        let wide = self.insn.opsize != 2;
        let (ip, dp) = (x.instruction as u32, x.data as u32);
        let (cs, ds) = (u32::from(x.instruction_selector), u32::from(x.data_selector));
        let mut words = [x.control.into(), x.status_word().into(), x.tag_word().into(), 0, 0, 0, 0];
        if self.mode == Mode::Real16 {
            let ip = (cs << 4).wrapping_add(ip);
            let dp = (ds << 4).wrapping_add(dp);
            words[3] = ip & 0xffff;
            words[4] = (ip >> 16) << 12 | u32::from(x.opcode);
            words[5] = dp & 0xffff;
            words[6] = (dp >> 16) << 12;
        } else {
            words[3] = ip;
            words[4] = cs | u32::from(x.opcode) << 16;
            words[5] = dp;
            words[6] = ds;
        }
        let width = if wide { 4 } else { 2 };
        for (n, mut word) in words.into_iter().enumerate() {
            // The unused halves of the 32-bit form are ones, as processors write them.
            let unused = match n {
                0..=2 => true,
                3 | 5 => self.mode == Mode::Real16,
                6 => self.mode != Mode::Real16,
                _ => false,
            };
            if wide && unused {
                word |= 0xffff_0000;
            }
            image[n * width..][..width].copy_from_slice(&word.to_le_bytes()[..width]);
        }
        7 * width
    }

    fn load_environment(&self, x: &mut X87, image: &[u8]) -> usize {
        let width = if self.insn.opsize != 2 { 4 } else { 2 };
        let word = |n: usize| {
            let mut bytes = [0; 4];
            bytes[..width].copy_from_slice(&image[n * width..][..width]);
            u32::from_le_bytes(bytes)
        };
        x.set_control_word(word(0) as u16);
        x.set_status_word(word(1) as u16);
        x.set_tag_word(word(2) as u16);
        if self.mode == Mode::Real16 {
            // The linear address goes back as an offset in a segment of zero.
            x.instruction = (word(3) & 0xffff | (word(4) >> 12 & 0xffff) << 16).into();
            x.opcode = word(4) as u16 & 0x7ff;
            x.data = (word(5) & 0xffff | (word(6) >> 12 & 0xffff) << 16).into();
            (x.instruction_selector, x.data_selector) = (0, 0);
        } else {
            x.instruction = word(3).into();
            x.instruction_selector = word(4) as u16;
            x.opcode = if width == 4 { (word(4) >> 16) as u16 & 0x7ff } else { 0 };
            x.data = word(5).into();
            x.data_selector = word(6) as u16;
        }
        7 * width
    }

    /// The segment has to allow the whole operand, at most 108 bytes, before any of it is touched.
    fn check_operand(&self, at: MemRef, len: usize) -> Result<(), Fault> {
        self.address(at.seg, self.offset(&at), len as u8)?;
        Ok(())
    }

    /// The linear address of byte `n` of a memory operand.
    fn byte_of(&self, at: MemRef, n: usize) -> u64 {
        let offset = self.offset(&at).wrapping_add(n as u64) & flags::mask(self.insn.adsize);
        self.linear(at.seg, offset)
    }

    /// Read `into.len()` bytes at `from` bytes into the operand, 8 and then 2 and 1 at a time.
    fn read_bytes(&mut self, at: MemRef, from: usize, into: &mut [u8]) -> Result<(), Fault> {
        self.check_operand(at, from + into.len())?;
        let mut done = 0;
        while done < into.len() {
            let size = piece(into.len() - done);
            let a = self.byte_of(at, from + done);
            let v = self.load(a, size as u8, Access::Read)?;
            into[done..done + size].copy_from_slice(&v.to_le_bytes()[..size]);
            done += size;
        }
        Ok(())
    }

    /// Write an operand, after asking for both its ends, so that one that crosses into a page it
    /// may not write leaves the other page as it was.
    fn write_bytes(&mut self, at: MemRef, bytes: &[u8]) -> Result<(), Fault> {
        self.check_operand(at, bytes.len())?;
        for n in [0, bytes.len() - 1] {
            let a = self.byte_of(at, n);
            self.load(a, 1, Access::ReadForWrite)?;
        }
        let mut done = 0;
        while done < bytes.len() {
            let size = piece(bytes.len() - done);
            let mut v = [0; 8];
            v[..size].copy_from_slice(&bytes[done..done + size]);
            let a = self.byte_of(at, done);
            self.store(a, size as u8, u64::from_le_bytes(v))?;
            done += size;
        }
        Ok(())
    }
}

/// The largest access of 1, 2, 4 or 8 bytes that fits in what is left.
fn piece(left: usize) -> usize {
    match left {
        8.. => 8,
        4.. => 4,
        2.. => 2,
        _ => 1,
    }
}
