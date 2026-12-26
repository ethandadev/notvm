//! What stands between Rust and translated code: the way in, the way out, and the call a lookup makes when
//! it has no answer.

use alloc::vec::Vec;
use core::mem::offset_of;

use crate::arm64::asm::*;
use crate::ir::Context;

/// Words that run anywhere, and where in them the three places are, in bytes from the first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glue {
    pub words: Vec<u32>,
    /// `extern "C" fn(context: *mut Context, code: *const u32)`: loads the guest's registers and calls the
    /// code. It comes back when the code returns or goes to `leave`.
    pub enter: usize,
    /// Stores the guest's registers and returns to whoever called `enter`. Code that does not return by
    /// itself comes here, with the stack pointer and x28 as it found them.
    pub leave: usize,
    /// Where a lookup without an answer calls. Not written yet.
    pub miss: Option<usize>,
}

/// What a call keeps for its caller, in pairs from the stack pointer up.
const KEPT: [(Reg, Reg); 6] = [(X29, X30), (X19, X20), (X21, X22), (X23, X24), (X25, X26), (X27, X28)];
/// The halves of v8 to v15 that it keeps too.
const KEPT_V: [(VReg, VReg); 4] = [(V8, V9), (V10, V11), (V12, V13), (V14, V15)];
const FRAME: i64 = 160;

const GPR: [(Reg, Reg); 8] = [(X0, X1), (X2, X3), (X4, X5), (X6, X7), (X8, X9), (X10, X11), (X12, X13), (X14, X15)];
const XMM: [(VReg, VReg); 8] = [(V0, V1), (V2, V3), (V4, V5), (V6, V7), (V8, V9), (V10, V11), (V12, V13), (V14, V15)];

fn write(a: &mut Asm) -> Result<(usize, usize)> {
    let gpr = |n: usize| PairAddr::off(X28, 16 * n as i64);
    // Pairs of Q registers reach 1008 bytes, so all of the context.
    let xmm = |n: usize| PairAddr::off(X28, (offset_of!(Context, xmm) + 32 * n) as i64);

    let enter = a.here();
    a.stp(Size::X, X29, X30, PairAddr::pre(SP, -FRAME))?;
    for (n, (x, y)) in KEPT.into_iter().enumerate().skip(1) {
        a.stp(Size::X, x, y, PairAddr::off(SP, 16 * n as i64))?;
    }
    for (n, (x, y)) in KEPT_V.into_iter().enumerate() {
        a.stp_v(VWidth::D, x, y, PairAddr::off(SP, 96 + 16 * n as i64))?;
    }
    a.mov(Size::X, X28, X0);
    a.mov(Size::X, X17, X1);
    for (n, (x, y)) in XMM.into_iter().enumerate() {
        a.ldp_v(VWidth::Q, x, y, xmm(n))?;
    }
    for (n, (x, y)) in GPR.into_iter().enumerate() {
        a.ldp(Size::X, x, y, gpr(n))?;
    }
    a.blr(X17);

    let leave = a.here();
    for (n, (x, y)) in GPR.into_iter().enumerate() {
        a.stp(Size::X, x, y, gpr(n))?;
    }
    for (n, (x, y)) in XMM.into_iter().enumerate() {
        a.stp_v(VWidth::Q, x, y, xmm(n))?;
    }
    for (n, (x, y)) in KEPT_V.into_iter().enumerate() {
        a.ldp_v(VWidth::D, x, y, PairAddr::off(SP, 96 + 16 * n as i64))?;
    }
    for (n, (x, y)) in KEPT.into_iter().enumerate().skip(1) {
        a.ldp(Size::X, x, y, PairAddr::off(SP, 16 * n as i64))?;
    }
    a.ldp(Size::X, X29, X30, PairAddr::post(SP, FRAME))?;
    a.ret(X30);
    Ok((enter, leave))
}

pub fn glue() -> Glue {
    let mut a = Asm::new();
    let written = write(&mut a).and_then(|places| Ok((places, a.finish()?)));
    let ((enter, leave), words) = written.expect("every form in the glue can be encoded");
    Glue { words, enter, leave, miss: None }
}
