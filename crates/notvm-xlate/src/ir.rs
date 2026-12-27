//! The form a front end and the arm64 back end share. It is deliberately small: a vocabulary, not a
//! second instruction list. Its four parts are the ones the plan wants to stay visible:
//!
//! * guest registers are pinned to arm64 registers, so an operand is a register number
//!   ([`Context::gpr`] keeps them in the same order);
//! * flags are separate optional results: an instruction says what it reads and writes ([`Effect`]),
//!   and the back end makes only what somebody looks at, and of the rest remembers how to ([`Place`]);
//! * every memory access has an [`Order`](crate::Order);
//! * what only one processor has goes straight to the assembler (`Asm::word` for what it lacks).

use core::ops::{BitAnd, BitOr, Sub};

use notvm_x86::{flags, Access};

/// A set of the six status flags, by their bits in RFLAGS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags(pub u16);

impl Flags {
    pub const NONE: Flags = Flags(0);
    pub const CF: Flags = Flags(1 << 0);
    pub const PF: Flags = Flags(1 << 2);
    pub const AF: Flags = Flags(1 << 4);
    pub const ZF: Flags = Flags(1 << 6);
    pub const SF: Flags = Flags(1 << 7);
    pub const OF: Flags = Flags(1 << 11);
    pub const ALL: Flags = Flags(1 | 1 << 2 | 1 << 4 | 1 << 6 | 1 << 7 | 1 << 11);
    /// Each flag by itself, in the order [`FlagState`] keeps them.
    pub const EACH: [Flags; 6] = [Flags::CF, Flags::PF, Flags::AF, Flags::ZF, Flags::SF, Flags::OF];

    pub fn has(self, other: Flags) -> bool {
        self.0 & other.0 != 0
    }

    /// The flag's bit in RFLAGS, for a set of one.
    pub fn bit(self) -> u32 {
        self.0.trailing_zeros()
    }
}

impl Context {
    /// What [`FlagState::rebuild`] takes, after code left at a miss.
    pub fn left_with(&self) -> Left<'_> {
        let Context { flags, status, nzcv, first, second, .. } = *self;
        Left { flags, status, nzcv, first, second, gpr: &self.gpr }
    }

    /// RFLAGS after code left where a block ended or refused an instruction.
    pub fn rflags(&self) -> u64 {
        FlagState([Place::Before; 6]).rebuild(&self.left_with())
    }
}

impl BitOr for Flags {
    type Output = Flags;
    fn bitor(self, other: Flags) -> Flags {
        Flags(self.0 | other.0)
    }
}

impl BitAnd for Flags {
    type Output = Flags;
    fn bitand(self, other: Flags) -> Flags {
        Flags(self.0 & other.0)
    }
}

impl Sub for Flags {
    type Output = Flags;
    fn sub(self, other: Flags) -> Flags {
        Flags(self.0 & !other.0)
    }
}

/// What one instruction does to the flags and whether it may stop half way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effect {
    pub reads: Flags,
    /// The flags it certainly overwrites.
    pub writes: Flags,
    /// It touches memory, so it may fault: every flag must be there to be rebuilt.
    pub faults: bool,
    /// It chooses where to go next and ends the block.
    pub ends: bool,
}

/// Where a flag is while translated code runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// In its bit of the saved flags (the upper part of x19).
    #[default]
    Saved,
    /// As the block before left it: saved, or remembered in x19 to x21 as [`Context::status`] says.
    Before,
    /// In NZCV: SF in N, ZF in Z, CF in C, OF in V.
    Nzcv,
    /// CF in C, the other way round, as a subtraction leaves it.
    NzcvInverted,
    /// Known to be clear.
    Zero,
    /// Nowhere: it can be worked out from values that are still there.
    From(Recipe),
}

/// What an instruction did, as far as its flags can be told from it later. The values are those from before
/// it or its result, whichever are left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `x + y`.
    Add,
    /// The sum is `x`, and `y` was added.
    Added,
    /// `x - y`.
    Sub,
    /// The difference is `x`, and `y` was taken away.
    Subtracted,
    /// Zero less something is `x`.
    Negated,
    /// `x & y`; with all ones, any logic whose result is `x`.
    And,
    /// `x` shifted by `y`, which is neither zero nor beyond its mask.
    Shl,
    Shr,
    Sar,
    /// CF and OF only: `x` came out of a turn, whatever the count.
    Rol,
    Ror,
    /// CF and OF only: whether the product of `x` and `y` needs its upper half.
    MulSigned,
    MulUnsigned,
    /// ZF only: `x` is zero.
    Zero,
    /// PF and AF only: `x` is the result, and `y` the operands XORed.
    Carried,
}

/// Where a value of a [`Recipe`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The low end of a guest's register.
    Guest(u8),
    /// x20 and x21.
    First,
    Second,
    Number(i32),
}

/// How to work flags out: an operation on `bytes` of two values, whatever is above them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recipe {
    pub kind: Kind,
    pub bytes: u8,
    pub x: Source,
    pub y: Source,
}

impl Recipe {
    /// The status flags of the operation, those that its kind speaks of.
    pub fn flags(&self, x: u64, y: u64) -> u64 {
        let bytes = self.bytes;
        let mask = flags::mask(bytes);
        let bits = 8 * u32::from(bytes);
        let top = |v: u64| v >> (bits - 1) & 1;
        let signed = |v: u64| flags::extend(v, bytes);
        let of_result = |r: u64| flags::logic(r & mask, bytes);
        let sum = |a: u64, b: u64| flags::add(a & mask, b & mask, false, bytes).1;
        let difference = |a: u64, b: u64| flags::sub(a & mask, b & mask, false, bytes).1;
        match self.kind {
            Kind::Add => sum(x, y),
            Kind::Added => sum(x.wrapping_sub(y), y),
            Kind::Sub => difference(x, y),
            Kind::Subtracted => difference(x.wrapping_add(y), y),
            Kind::Negated => difference(0, x.wrapping_neg()),
            Kind::And => of_result(x & y),
            Kind::Shl => {
                let (x, n) = (x & mask, y as u32);
                let carry = if n <= bits { x >> (bits - n) & 1 } else { 0 };
                let r = x << n;
                of_result(r) | carry | (top(r) ^ carry) << 11
            }
            Kind::Shr => {
                let (x, n) = (x & mask, y as u32);
                of_result(x >> n) | x >> (n - 1) & 1 | top(x) << 11
            }
            Kind::Sar => {
                let (x, n) = (signed(x), y as u32);
                of_result((x >> n) as u64) | (x >> (n - 1)) as u64 & 1
            }
            Kind::Rol => x & 1 | (top(x) ^ x & 1) << 11,
            Kind::Ror => top(x) | (top(x) ^ x >> (bits - 2) & 1) << 11,
            Kind::MulSigned => {
                let product = i128::from(signed(x)) * i128::from(signed(y));
                let over = product != i128::from(signed(product as u64));
                u64::from(over) | u64::from(over) << 11
            }
            Kind::MulUnsigned => {
                let over = u128::from(x & mask) * u128::from(y & mask) > u128::from(mask);
                u64::from(over) | u64::from(over) << 11
            }
            Kind::Zero => u64::from(x & mask == 0) << 6,
            Kind::Carried => of_result(x) & flags::PF | (x ^ y) & flags::AF,
        }
    }
}

/// The kinds that speak of every flag and need no number: what one block may leave for the next to remember.
pub(crate) const WHOLE: [Kind; 6] = [Kind::Add, Kind::Added, Kind::Sub, Kind::Subtracted, Kind::Negated, Kind::And];

/// What [`Context::status`] is for a recipe of x20 and x21: bit 15, the kind's place in [`WHOLE`] and the size.
pub(crate) fn remembered(kind: Kind, bytes: u8) -> Option<u16> {
    let kind = WHOLE.iter().position(|&k| k == kind)? as u16;
    Some(1 << 15 | kind << 2 | bytes.trailing_zeros() as u16)
}

/// The status flags that x19 to x21 stand for between two blocks.
fn status(status: u64, first: u64, second: u64) -> u64 {
    if status >> 15 & 1 == 0 {
        return status;
    }
    let kind = WHOLE[(status >> 2 & 7) as usize];
    Recipe { kind, bytes: 1 << (status & 3), x: Source::First, y: Source::Second }.flags(first, second)
}

/// The registers that flags are rebuilt from, as they are where the code left.
#[derive(Clone, Copy, Debug)]
pub struct Left<'a> {
    /// As the [`Context`] has them.
    pub flags: u64,
    pub status: u64,
    /// The NZCV register as MRS reads it.
    pub nzcv: u64,
    /// x20 and x21.
    pub first: u64,
    pub second: u64,
    pub gpr: &'a [u64; 16],
}

/// Where each flag of [`Flags::EACH`] is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlagState(pub [Place; 6]);

impl FlagState {
    /// RFLAGS from the registers as they are.
    pub fn rebuild(&self, left: &Left) -> u64 {
        // Either all the flags that anybody looks at are as the block before left them, or none is.
        let saved =
            if self.0.contains(&Place::Before) { status(left.status, left.first, left.second) } else { left.status };
        let mut out = left.flags & !flags::STATUS | saved & flags::STATUS;
        let source = |s: Source| match s {
            Source::Guest(n) => left.gpr[usize::from(n)],
            Source::First => left.first,
            Source::Second => left.second,
            Source::Number(n) => n as u64,
        };
        for (flag, place) in Flags::EACH.into_iter().zip(self.0) {
            let in_nzcv = |f: Flags| {
                left.nzcv
                    >> match f {
                        Flags::SF => 31,
                        Flags::ZF => 30,
                        Flags::CF => 29,
                        _ => 28,
                    }
                    & 1
            };
            let value = match place {
                Place::Saved | Place::Before => continue,
                Place::Nzcv => in_nzcv(flag),
                Place::NzcvInverted => in_nzcv(flag) ^ 1,
                Place::Zero => 0,
                Place::From(recipe) => recipe.flags(source(recipe.x), source(recipe.y)) >> flag.bit() & 1,
            };
            out = out & !u64::from(flag.0) | value << flag.bit();
        }
        out
    }
}

/// One word of the code that may fault, and how to give the guest the state from before its
/// instruction. The guest's registers are in x0 to x15 and still as they were.
///
/// With [`Through::Rows`](crate::Through) the word is not the access but the one after the `BL` that a
/// lookup without an answer makes: what x30 holds there, less where the code starts, over 4.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Site {
    /// The word's number in [`Code::words`](crate::Code).
    pub word: u32,
    /// The instruction's number in the block.
    pub insn: u32,
    /// Its RIP.
    pub rip: u64,
    pub flags: FlagState,
    /// How many bytes the word reaches, and what for.
    pub size: u8,
    pub why: Access,
}

/// How many rows of [`Jump`] there are; an address's row is its low bits.
pub const JUMPS: usize = 1 << 12;

/// Where a linked block goes whose next address is only known when it runs, or is in another page. It may
/// go to `code` if `rip` is that address and the row of `notvm_x86::rows` for it lets it be fetched and has
/// the same `offset`: then the page is still the one the code was made from. Otherwise it leaves.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Jump {
    pub rip: u64,
    pub offset: u64,
    /// The address of the block's first word; zero for no block.
    pub code: u64,
    /// To make 32 bytes of it.
    pub unused: u64,
}

/// What translated code keeps outside registers. It gets a pointer to one in x28. It reads
/// `fs_base` and `gs_base` and writes `rip` and `refused`; `site` and `link` it only ever sets, so whoever
/// enters clears them. `gpr`, `xmm`, `flags` and `left` are for the glue, which keeps them in registers while
/// code runs and stores them back.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub gpr: [u64; 16],
    pub rip: u64,
    /// RFLAGS on the way in. After that only the flags that are not in `status`.
    pub flags: u64,
    /// CF, PF, AF, ZF, SF and OF at their places in RFLAGS; or, with bit 15 set, what operation on `first` and
    /// `second` they are the flags of. Only code and the glue write it: [`Context::rflags`] reads it.
    pub status: u64,
    pub fs_base: u64,
    pub gs_base: u64,
    /// Not zero when the code left before one of its instructions, whose number in the block plus one
    /// this is: a CALL, JMP or RET that found its target not canonical, a DIV that would raise #DE or has a
    /// 128-bit dividend, or an operand that is not aligned as it must be. Nothing of that instruction is done:
    /// registers, memory, the stack and the flags are as before it and `rip` names it, so that the
    /// interpreter does it and raises the fault. It must not be entered in translated code again.
    pub refused: u64,

    // From here on only `Through::Rows` and `linked` code use it, and the glue.
    /// How many more instructions may run. A linked block takes its `done` off at its start, and leaves
    /// with nothing done, and nothing taken off, where that would go below zero. Code that leaves half way
    /// has taken off all of the block: whoever entered it gives back what was not done.
    /// Below 2^47.
    pub left: i64,
    /// The address of `notvm_x86::rows::ROWS` rows.
    pub rows: u64,
    /// The address of [`JUMPS`] rows of [`Jump`], for linked blocks.
    pub jumps: u64,
    /// The address of the 32 bits of `notvm_x86::Signals`, and which of them a linked block leaves for at
    /// its start.
    pub signals: u64,
    pub mask: u64,
    /// Where a lookup without an answer calls ([`Glue::miss`](crate::Glue)), and where code goes to leave
    /// ([`Glue::leave`](crate::Glue)). Code calls 4 bytes past `miss` where no row could answer, as for a
    /// locked access across 16 bytes: then `helper` is not asked and the code leaves.
    pub miss: u64,
    pub leave: u64,
    /// Where a linked block calls that wants to see flags which are only remembered
    /// ([`Glue::settle`](crate::Glue)).
    pub settle: u64,
    /// `extern "C" fn(context: *mut Context, site: u64, linear: u64) -> u64`, which the glue calls on a
    /// miss, with x30 as the lookup left it. Zero: the row is filled, look again. Otherwise the code leaves
    /// before the instruction. A lookup never matches an access that reaches into a second page, so for one
    /// (`linear % 4096 + size > 4096`, with the site's `size`) the answer must not be zero.
    pub helper: u64,
    /// Not zero when the code left at a miss: the x30 of it, which finds the [`Site`]. Then `gpr`, `flags`,
    /// `nzcv`, `first` and `second` are what [`FlagState::rebuild`] takes, and `rip` is not written.
    pub site: u64,
    /// Not zero when a linked block left through a [`Link`](crate::Link) that leads nowhere yet: the
    /// address of its word.
    pub link: u64,
    pub nzcv: u64,
    pub first: u64,
    pub second: u64,
    /// The guest's XMM registers; in v0 to v15 while code runs.
    pub xmm: [u128; 16],
}
