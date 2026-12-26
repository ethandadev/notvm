//! Who has which register in translated code.
//!
//! x0 to x15 are the guest's registers in x86's order (RAX, RCX, RDX, RBX, RSP, RBP, RSI, RDI, R8
//! to R15). x18 is macOS's. x29 and x30 stay as the caller left them, except with
//! [`Through::Rows`](crate::Through) or [`linked`](crate::Options), where the code goes back through
//! [`Context::leave`](crate::Context) and whoever owns that place puts them back.

use super::asm::*;

pub const GUEST: [Reg; 16] = [X0, X1, X2, X3, X4, X5, X6, X7, X8, X9, X10, X11, X12, X13, X14, X15];

/// An address being computed, and its scratch.
pub const ADDR: Reg = X16;
pub const ADDR2: Reg = X17;
/// RFLAGS, with the flags that are [`Place::Saved`](crate::Place) in it.
pub const SAVED: Reg = X19;
/// The last result, for PF and AF.
pub const RESULT: Reg = X20;
/// The last operands XORed, for AF.
pub const OPERANDS: Reg = X21;
/// Values in hand. None lives past its instruction.
pub const T1: Reg = X22;
pub const T2: Reg = X23;
pub const T3: Reg = X24;
pub const T4: Reg = X27;
/// For putting a flag into [`SAVED`].
pub const FLAG: Reg = X25;
/// The next RIP, set by the instruction that ends the block; a value in hand otherwise.
pub const NEXT: Reg = X26;
/// The [`Context`](crate::Context).
pub const CONTEXT: Reg = X28;
/// With [`Through::Rows`](crate::Through), the address of the rows, all through a block that looks in them.
/// It saves a load at every access. A backtrace taken inside such a block ends there.
pub const TABLE: Reg = X29;
/// A row's tag while it is looked at; a `BL` to the miss leaves the site's address here.
pub const TAG: Reg = X30;
