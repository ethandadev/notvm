//! The x87 opcodes, D8 to DF.
//!
//! The instruction is decoded to [`Op::X87`] with its memory operand, if it has one, and the eleven
//! opcode bits the x87 keeps (FOP: the low three of the first byte, then the ModRM byte).
//! [`x87`] says which instruction those bits are.

use super::{Decoder, Stop};
use crate::f80::Constant;
use crate::insn::{Op, Operand};

pub(super) fn decode(d: &mut Decoder, opcode: u8) -> Result<(), Stop> {
    let fop = u16::from(opcode & 7) << 8 | u16::from(d.peek()?);
    let m = d.modrm()?;
    let memory = if m.rm.is_memory() {
        let size = x87(fop).map_or(0, |i| i.memory_size(d.out.opsize));
        d.rm(&m, size)
    } else {
        Operand::None
    };
    d.set(Op::X87, memory, Operand::Imm(fop.into()));
    Ok(())
}

/// What an instruction's other operand is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// ST(i).
    St(u8),
    /// 32, 64 and 80-bit floating point in memory.
    Single,
    Double,
    Extended,
    /// 16, 32 and 64-bit integers in memory.
    Int16,
    Int32,
    Int64,
    /// Packed decimal, 80 bits.
    Bcd,
}

/// Arithmetic of a destination and a source; "reversed" takes the source first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binary {
    Add,
    Mul,
    Sub,
    SubReversed,
    Div,
    DivReversed,
}

/// The instructions that replace ST0, or ST0 and ST1, by a function of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    ChangeSign,
    Absolute,
    SquareRoot,
    RoundInteger,
    Exp2Minus1,
    Sine,
    Cosine,
    /// Also push.
    SineCosine,
    Tangent,
    Extract,
    /// Of ST0 and ST1, left in ST0.
    Scale,
    Remainder,
    RemainderNearest,
    /// Of ST0 and ST1, left in ST1, and ST0 popped.
    Arctangent,
    YLog2X,
    YLog2XPlus1,
}

/// One x87 instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum X87Op {
    /// ST0 = ST0 op source.
    Arithmetic(Binary, Place),
    /// ST(i) = ST(i) op ST0.
    ArithmeticTo {
        op: Binary,
        i: u8,
        pop: bool,
    },
    Compare {
        with: Place,
        quiet: bool,
        pops: u8,
    },
    /// FCOMI and its kin, which answer in EFLAGS.
    CompareFlags {
        i: u8,
        quiet: bool,
        pop: bool,
    },
    Test,
    Examine,
    Load(Place),
    Store {
        to: Place,
        pop: bool,
        truncate: bool,
    },
    Exchange(u8),
    Free {
        i: u8,
        pop: bool,
    },
    /// FCMOVcc: the flags that make it move, any of them; or, negated, none of them.
    Move {
        flags: u64,
        negated: bool,
        i: u8,
    },
    Push(Constant),
    Apply(Function),
    /// FNOP, which waits despite its name.
    Nop,
    /// The 8087's and 287's FNENI, FNDISI and FNSETPM, which do nothing now.
    Ignored,
    DecrementTop,
    IncrementTop,
    Initialize,
    ClearExceptions,
    LoadControl,
    StoreControl,
    /// To memory, or to AX.
    StoreStatus {
        ax: bool,
    },
    LoadEnvironment,
    StoreEnvironment,
    Restore,
    Save,
}

impl X87Op {
    /// Bytes of memory the instruction reaches; `opsize` chooses between the 16 and 32-bit forms
    /// of the environment.
    fn memory_size(self, opsize: u8) -> u8 {
        use X87Op::*;
        let of = |p| match p {
            Place::St(_) => 0,
            Place::Int16 => 2,
            Place::Single | Place::Int32 => 4,
            Place::Double | Place::Int64 => 8,
            Place::Extended | Place::Bcd => 10,
        };
        match self {
            Arithmetic(_, p) | Load(p) => of(p),
            Compare { with, .. } => of(with),
            Store { to, .. } => of(to),
            LoadControl | StoreControl | StoreStatus { .. } => 2,
            LoadEnvironment | StoreEnvironment => {
                if opsize == 2 {
                    14
                } else {
                    28
                }
            }
            Restore | Save => {
                if opsize == 2 {
                    94
                } else {
                    108
                }
            }
            _ => 0,
        }
    }

    /// Whether a pending unmasked exception is raised first, as before every instruction but the
    /// "no wait" ones.
    pub fn waits(self) -> bool {
        use X87Op::*;
        !matches!(
            self,
            Ignored | Initialize | ClearExceptions | StoreControl | StoreStatus { .. } | StoreEnvironment | Save
        )
    }

    /// Whether the instruction leaves FIP, FDP and FOP alone.
    pub fn is_control(self) -> bool {
        use X87Op::*;
        matches!(
            self,
            Nop | Ignored
                | Initialize
                | ClearExceptions
                | LoadControl
                | StoreControl
                | StoreStatus { .. }
                | LoadEnvironment
                | StoreEnvironment
                | Restore
                | Save
        )
    }
}

/// The instruction eleven opcode bits are; `None` is #UD.
pub fn x87(fop: u16) -> Option<X87Op> {
    use Binary::*;
    use Function::*;
    use X87Op::*;
    let (opcode, modrm) = (fop >> 8 & 7, fop as u8);
    let (group, i) = (modrm >> 3 & 7, modrm & 7);
    let store = |to, pop| Store { to, pop, truncate: false };
    let truncate = |to| Store { to, pop: true, truncate: true };
    // The eight of D8, DA, DC and DE: add, mul, com, comp, sub, subr, div, divr.
    let source = |place| match group {
        0 => Arithmetic(Add, place),
        1 => Arithmetic(Mul, place),
        2 | 3 => Compare { with: place, quiet: false, pops: group - 2 },
        4 => Arithmetic(Sub, place),
        5 => Arithmetic(SubReversed, place),
        6 => Arithmetic(Div, place),
        _ => Arithmetic(DivReversed, place),
    };
    // With ST(i) as the destination, the encodings of the reversed forms trade places.
    let to = |pop| {
        let op = [Add, Mul, Add, Add, SubReversed, Sub, DivReversed, Div][usize::from(group)];
        ArithmeticTo { op, i, pop }
    };
    if modrm < 0xc0 {
        return Some(match (opcode, group) {
            (0, _) => source(Place::Single),
            (2, _) => source(Place::Int32),
            (4, _) => source(Place::Double),
            (6, _) => source(Place::Int16),
            (1, 0) => Load(Place::Single),
            (1, 2 | 3) => store(Place::Single, group == 3),
            (1, 4) => LoadEnvironment,
            (1, 5) => LoadControl,
            (1, 6) => StoreEnvironment,
            (1, 7) => StoreControl,
            (3, 0) => Load(Place::Int32),
            (3, 1) => truncate(Place::Int32),
            (3, 2 | 3) => store(Place::Int32, group == 3),
            (3, 5) => Load(Place::Extended),
            (3, 7) => store(Place::Extended, true),
            (5, 0) => Load(Place::Double),
            (5, 1) => truncate(Place::Int64),
            (5, 2 | 3) => store(Place::Double, group == 3),
            (5, 4) => Restore,
            (5, 6) => Save,
            (5, 7) => StoreStatus { ax: false },
            (7, 0) => Load(Place::Int16),
            (7, 1) => truncate(Place::Int16),
            (7, 2 | 3) => store(Place::Int16, group == 3),
            (7, 4) => Load(Place::Bcd),
            (7, 5) => Load(Place::Int64),
            (7, 6) => store(Place::Bcd, true),
            (7, 7) => store(Place::Int64, true),
            _ => return None,
        });
    }
    let moves = |negated| {
        use crate::flags::{CF, PF, ZF};
        Move { flags: [CF, ZF, CF | ZF, PF][usize::from(group)], negated, i }
    };
    Some(match (opcode, group) {
        (0, _) => source(Place::St(i)),
        (1, 0) => Load(Place::St(i)),
        // Also DD C8 and DF C8, undocumented.
        (1 | 5 | 7, 1) => Exchange(i),
        (1, 2) if i == 0 => Nop,
        // D9 D8, DF D0 and DF D8 are undocumented FSTPs.
        (1, 3) | (7, 2 | 3) => store(Place::St(i), true),
        (1, _) => match modrm {
            0xe0 => Apply(ChangeSign),
            0xe1 => Apply(Absolute),
            0xe4 => Test,
            0xe5 => Examine,
            0xe8 => Push(Constant::One),
            0xe9 => Push(Constant::Log2Ten),
            0xea => Push(Constant::Log2E),
            0xeb => Push(Constant::Pi),
            0xec => Push(Constant::Log10Two),
            0xed => Push(Constant::LnTwo),
            0xee => Push(Constant::Zero),
            0xf0 => Apply(Exp2Minus1),
            0xf1 => Apply(YLog2X),
            0xf2 => Apply(Tangent),
            0xf3 => Apply(Arctangent),
            0xf4 => Apply(Extract),
            0xf5 => Apply(RemainderNearest),
            0xf6 => DecrementTop,
            0xf7 => IncrementTop,
            0xf8 => Apply(Remainder),
            0xf9 => Apply(YLog2XPlus1),
            0xfa => Apply(SquareRoot),
            0xfb => Apply(SineCosine),
            0xfc => Apply(RoundInteger),
            0xfd => Apply(Scale),
            0xfe => Apply(Sine),
            0xff => Apply(Cosine),
            _ => return None,
        },
        (2, 0..=3) => moves(false),
        (2, _) if modrm == 0xe9 => Compare { with: Place::St(1), quiet: true, pops: 2 },
        (3, 0..=3) => moves(true),
        (3, 4) => match i {
            0 | 1 | 4 => Ignored,
            2 => ClearExceptions,
            3 => Initialize,
            _ => return None,
        },
        (3, 5 | 6) => CompareFlags { i, quiet: group == 5, pop: false },
        (4, 0 | 1 | 4..=7) => to(false),
        // DC D0, DC D8 and DE D0 are undocumented FCOMs.
        (4, 2 | 3) => Compare { with: Place::St(i), quiet: false, pops: group - 2 },
        (5, 0) => Free { i, pop: false },
        (5, 2 | 3) => store(Place::St(i), group == 3),
        (5, 4 | 5) => Compare { with: Place::St(i), quiet: true, pops: group - 4 },
        (6, 0 | 1 | 4..=7) => to(true),
        (6, 2) => Compare { with: Place::St(i), quiet: false, pops: 1 },
        (6, 3) if i == 1 => Compare { with: Place::St(1), quiet: false, pops: 2 },
        (7, 0) => Free { i, pop: true },
        (7, 4) if i == 0 => StoreStatus { ax: true },
        (7, 5 | 6) => CompareFlags { i, quiet: group == 5, pop: true },
        _ => return None,
    })
}
