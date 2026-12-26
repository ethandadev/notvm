//! An arm64 assembler for the translator's back end.
//!
//! A register field takes only the registers it can name: [`RegZr`] where 31 means the zero register,
//! [`RegSp`] where it means the stack pointer, [`VReg`] for the vector file. A method that can be given
//! something its instruction cannot say returns a [`Result`] and then writes nothing.
//!
//! The architecture assumed is Apple's M1 and later: LSE, RCpc and RCpc2, FlagM and FlagM2, FP16, FRINTTS,
//! CRC32, AES and PMULL, dot products.

use alloc::vec::Vec;

/// Makes an enum of operations with a list of all of them, so that the tests reach every one.
macro_rules! ops {
    ($(#[$meta:meta])* $name:ident { $($(#[$each:meta])* $op:ident = $value:expr),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($(#[$each])* $op),* }

        impl $name {
            /// Every operation, in the order written.
            pub const ALL: &'static [$name] = &[$($name::$op),*];

            // Unused where an operation is matched on and not encoded from its value.
            #[allow(dead_code)]
            pub(super) fn code(self) -> u32 {
                match self { $($name::$op => $value),* }
            }
        }
    };
}

/// Why an instruction was not written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A value, offset, shift or lane the instruction cannot say.
    Immediate,
    /// Registers that may not be used together, or in this place.
    Register,
    /// An operation that has no form of this size or arrangement.
    Form,
    /// A branch or address too far away for its instruction, or not on a boundary it can reach.
    Range,
    /// A label that was never bound, or bound twice.
    Label,
}

pub type Result<T = ()> = core::result::Result<T, Error>;

/// One of X0 to X30 (W0 to W30 where the size says so).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reg(u8);

impl Reg {
    pub const fn new(number: u8) -> Option<Reg> {
        if number < 31 {
            Some(Reg(number))
        } else {
            None
        }
    }

    pub const fn number(self) -> u8 {
        self.0
    }
}

/// One of V0 to V31, whatever part of it the instruction uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct VReg(u8);

impl VReg {
    pub const fn new(number: u8) -> Option<VReg> {
        if number < 32 {
            Some(VReg(number))
        } else {
            None
        }
    }

    pub const fn number(self) -> u8 {
        self.0
    }

    fn field(self) -> u32 {
        u32::from(self.0)
    }
}

macro_rules! names {
    ($type:ident: $($name:ident $number:literal),*) => { $(pub const $name: $type = $type($number);)* };
}

names!(Reg: X0 0, X1 1, X2 2, X3 3, X4 4, X5 5, X6 6, X7 7, X8 8, X9 9, X10 10, X11 11, X12 12, X13 13, X14 14,
    X15 15, X16 16, X17 17, X18 18, X19 19, X20 20, X21 21, X22 22, X23 23, X24 24, X25 25, X26 26, X27 27, X28 28,
    X29 29, X30 30);
names!(VReg: V0 0, V1 1, V2 2, V3 3, V4 4, V5 5, V6 6, V7 7, V8 8, V9 9, V10 10, V11 11, V12 12, V13 13, V14 14,
    V15 15, V16 16, V17 17, V18 18, V19 19, V20 20, V21 21, V22 22, V23 23, V24 24, V25 25, V26 26, V27 27, V28 28,
    V29 29, V30 30, V31 31);

/// The zero register, XZR or WZR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zr;

/// The stack pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sp;

pub const ZR: Zr = Zr;
pub const SP: Sp = Sp;

mod sealed {
    pub trait Zr {}
    pub trait Sp {}
    impl Zr for super::Reg {}
    impl Zr for super::Zr {}
    impl Sp for super::Reg {}
    impl Sp for super::Sp {}
}

/// What a field takes where register 31 is the zero register.
pub trait RegZr: Copy + sealed::Zr {
    fn field(self) -> u32;
}

/// What a field takes where register 31 is the stack pointer.
pub trait RegSp: Copy + sealed::Sp {
    fn field(self) -> u32;
}

impl RegZr for Reg {
    fn field(self) -> u32 {
        u32::from(self.0)
    }
}

impl RegZr for Zr {
    fn field(self) -> u32 {
        31
    }
}

impl RegSp for Reg {
    fn field(self) -> u32 {
        u32::from(self.0)
    }
}

impl RegSp for Sp {
    fn field(self) -> u32 {
        31
    }
}

/// The width of an integer operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    W,
    X,
}

impl Size {
    pub const fn bits(self) -> u32 {
        match self {
            Size::W => 32,
            Size::X => 64,
        }
    }

    /// The `sf` bit.
    fn sf(self) -> u32 {
        match self {
            Size::W => 0,
            Size::X => 1 << 31,
        }
    }
}

/// A two's complement field of `bits` bits holding `value`, if it fits.
fn signed(value: i64, bits: u32) -> Option<u32> {
    let limit = 1i64 << (bits - 1);
    (-limit..limit).contains(&value).then(|| (value as u32) & ((1u32 << bits) - 1))
}

fn check(good: bool, error: Error) -> Result {
    if good {
        Ok(())
    } else {
        Err(error)
    }
}

mod atomic;
mod bits;
mod branch;
mod constant;
mod flags;
mod fp;
mod int;
mod lane;
mod mem;
mod pair;
mod simd;
mod simd_mem;
mod system;

pub use atomic::*;
pub use bits::*;
pub use branch::{branch_word, Label, Target};
use branch::{Fixup, Reach};
pub use constant::*;
pub use fp::*;
pub use int::*;
pub use lane::*;
pub use mem::*;
pub use pair::*;
pub use simd::*;
pub use simd_mem::*;
pub use system::*;

/// Instructions in the making. [`Asm::finish`] joins the branches to their labels.
#[derive(Debug, Default)]
pub struct Asm {
    words: Vec<u32>,
    /// Each label's place, as an index into `words`, once bound.
    labels: Vec<Option<usize>>,
    fixups: Vec<Fixup>,
}

impl Asm {
    pub fn new() -> Asm {
        Asm::default()
    }

    /// The instructions so far. Branches to labels are not joined yet.
    pub fn words(&self) -> &[u32] {
        &self.words
    }

    /// Where the next instruction goes, in bytes from the first.
    pub fn here(&self) -> usize {
        self.words.len() * 4
    }

    /// Writes a word as it is.
    pub fn word(&mut self, word: u32) {
        self.words.push(word);
    }

    /// The finished instructions, with every branch joined to its label.
    pub fn finish(mut self) -> Result<Vec<u32>> {
        self.join()?;
        Ok(self.words)
    }
}
