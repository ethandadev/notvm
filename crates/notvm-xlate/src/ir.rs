//! The form a front end and the arm64 back end share. It is deliberately small: a vocabulary, not a
//! second instruction list. Its four parts are the ones the plan wants to stay visible:
//!
//! * guest registers are pinned to arm64 registers, so an operand is a register number
//!   ([`Context::gpr`] keeps them in the same order);
//! * flags are separate optional results: an instruction says what it reads and writes ([`Effect`]),
//!   and the back end makes only what somebody looks at, wherever is cheapest ([`Place`]);
//! * every memory access has an [`Order`](crate::Order);
//! * what only one processor has goes straight to the assembler (`Asm::word` for what it lacks).

use core::ops::{BitAnd, BitOr, Sub};

use notvm_x86::Access;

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
    /// In its bit of the saved RFLAGS (x19).
    #[default]
    Saved,
    /// In NZCV: SF in N, ZF in Z, CF in C, OF in V.
    Nzcv,
    /// CF in C, the other way round, as a subtraction leaves it.
    NzcvInverted,
    /// Known to be clear.
    Zero,
    /// PF and AF only: from the last result (x20), and for AF the operands XORed (x21).
    Lazy,
}

/// Where each flag of [`Flags::EACH`] is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlagState(pub [Place; 6]);

impl FlagState {
    /// RFLAGS from the registers as they are: `saved` is x19, `nzcv` the NZCV register as MRS
    /// reads it, `result` x20 and `operands` x21.
    pub fn rebuild(&self, saved: u64, nzcv: u64, result: u64, operands: u64) -> u64 {
        let mut out = saved;
        for (flag, place) in Flags::EACH.into_iter().zip(self.0) {
            let in_nzcv = |f: Flags| {
                nzcv >> match f {
                    Flags::SF => 31,
                    Flags::ZF => 30,
                    Flags::CF => 29,
                    _ => 28,
                } & 1
            };
            let value = match place {
                Place::Saved => continue,
                Place::Nzcv => in_nzcv(flag),
                Place::NzcvInverted => in_nzcv(flag) ^ 1,
                Place::Zero => 0,
                Place::Lazy if flag == Flags::PF => u64::from((result as u8).count_ones().is_multiple_of(2)),
                Place::Lazy => (result ^ operands) >> 4 & 1,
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
/// `flags`, `fs_base` and `gs_base` and writes `flags`, `rip` and `refused`; `site` and `link` it only ever
/// sets, so whoever enters clears them. `gpr` is for whoever enters and
/// leaves the code, which loads x0 to x15 from it and stores them back.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub gpr: [u64; 16],
    pub rip: u64,
    pub flags: u64,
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
    /// `extern "C" fn(context: *mut Context, site: u64, linear: u64) -> u64`, which the glue calls on a
    /// miss, with x30 as the lookup left it. Zero: the row is filled, look again. Otherwise the code leaves
    /// before the instruction. A lookup never matches an access that reaches into a second page, so for one
    /// (`linear % 4096 + size > 4096`, with the site's `size`) the answer must not be zero.
    pub helper: u64,
    /// Not zero when the code left at a miss: the x30 of it, which finds the [`Site`]. Then `saved`,
    /// `nzcv`, `result` and `operands` are what [`FlagState::rebuild`] takes, and `rip` and `flags` are not
    /// written.
    pub site: u64,
    /// Not zero when a linked block left through a [`Link`](crate::Link) that leads nowhere yet: the
    /// address of its word.
    pub link: u64,
    pub saved: u64,
    pub nzcv: u64,
    pub result: u64,
    pub operands: u64,
    /// The guest's XMM registers; in v0 to v15 while code runs.
    pub xmm: [u128; 16],
}
