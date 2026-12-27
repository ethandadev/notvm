//! What stands between Rust and translated code: the way in, the way out, and the call a lookup makes when
//! it has no answer.

use alloc::vec::Vec;
use core::mem::offset_of;

use crate::arm64::asm::*;
use crate::arm64::emit;
use crate::arm64::regs::{FIRST, FLAGS_AT, SAVED, SECOND, SPENT, TABLE, TAG};
use crate::ir::Context;
use notvm_x86::flags::STATUS;

/// Words that run anywhere, and where in them the three places are, in bytes from the first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glue {
    pub words: Vec<u32>,
    /// `extern "C" fn(context: *mut Context, code: *const u32)`: loads the guest's registers and calls the
    /// code. It comes back when the code returns or goes to `leave`.
    pub enter: usize,
    /// Stores the guest's registers, RFLAGS and what is left, and returns to whoever called `enter`. Code that does not return by
    /// itself comes here, with the stack pointer and x28 as it found them.
    pub leave: usize,
    /// Where a lookup without an answer calls, with the linear address in x16. It keeps every register but
    /// x17, NZCV and v0 to v31, and asks [`Context::helper`](crate::Context); on zero it returns, else it
    /// stores what [`Context::site`](crate::Context) documents and the guest's registers, and leaves. A call
    /// 4 bytes further on leaves without asking: for an access that no row can make.
    pub miss: Option<usize>,
    /// Works out the flags that [`Context::status`](crate::Context) only remembers. It keeps the guest's
    /// registers, x20 and x21.
    pub settle: usize,
}

/// What a call keeps for its caller, in pairs from the stack pointer up.
const KEPT: [(Reg, Reg); 6] = [(X29, X30), (X19, X20), (X21, X22), (X23, X24), (X25, X26), (X27, X28)];
/// The halves of v8 to v15 that it keeps too.
const KEPT_V: [(VReg, VReg); 4] = [(V8, V9), (V10, V11), (V12, V13), (V14, V15)];
const FRAME: i64 = 160;

const GPR: [(Reg, Reg); 8] = [(X0, X1), (X2, X3), (X4, X5), (X6, X7), (X8, X9), (X10, X11), (X12, X13), (X14, X15)];
const XMM: [(VReg, VReg); 8] = [(V0, V1), (V2, V3), (V4, V5), (V6, V7), (V8, V9), (V10, V11), (V12, V13), (V14, V15)];

/// What [`miss`] keeps on the stack around the helper: x0 to x17, x30 and NZCV, and v0 to v31.
const MISS_FRAME: u32 = 18 * 8 + 16 + 32 * 16;

/// The registers of a general pair around the helper's call, x0 to x17, and where each pair is.
fn scratch() -> impl Iterator<Item = (Reg, Reg, i64)> {
    GPR.into_iter().chain([(X16, X17)]).enumerate().map(|(n, (x, y))| (x, y, 16 * n as i64))
}

fn vectors() -> impl Iterator<Item = (VReg, VReg, i64)> {
    let all = (0..16).map(|n| (VReg::new(2 * n), VReg::new(2 * n + 1)));
    all.zip(0i64..).filter_map(|((x, y), n)| Some((x?, y?, 160 + 32 * n)))
}

/// Writes the miss, and says where it starts.
fn miss(a: &mut Asm, leave: Label) -> Result<usize> {
    let field = |offset: usize| Addr::off(X28, offset as i64);
    let (ask, give_up) = (a.label(), a.label());
    let start = a.here();
    a.b(ask)?;
    // 4 bytes on: x30 is the site, and the guest's registers, NZCV and the flags' are as they were.
    a.bind(give_up)?;
    a.str(Width::X, X30, field(offset_of!(Context, site)))?;
    a.mrs(X17, SysReg::NZCV)?;
    a.str(Width::X, X17, field(offset_of!(Context, nzcv)))?;
    a.b(leave)?;

    a.bind(ask)?;
    a.sub_imm(Size::X, SP, SP, MISS_FRAME)?;
    for (x, y, at) in scratch() {
        a.stp(Size::X, x, y, PairAddr::off(SP, at))?;
    }
    a.mrs(X0, SysReg::NZCV)?;
    a.stp(Size::X, X30, X0, PairAddr::off(SP, 144))?;
    for (x, y, at) in vectors() {
        a.stp_v(VWidth::Q, x, y, PairAddr::off(SP, at))?;
    }
    // x19 to x29 are the callee's to keep.
    a.mov(Size::X, X0, X28);
    a.mov(Size::X, X1, X30);
    a.mov(Size::X, X2, X16);
    a.ldr(Width::X, X17, field(offset_of!(Context, helper)))?;
    a.blr(X17);
    a.mov(Size::X, X17, X0);
    for (x, y, at) in vectors() {
        a.ldp_v(VWidth::Q, x, y, PairAddr::off(SP, at))?;
    }
    a.ldp(Size::X, X30, X0, PairAddr::off(SP, 144))?;
    a.msr(SysReg::NZCV, X0)?;
    for (x, y, at) in scratch().take(8) {
        a.ldp(Size::X, x, y, PairAddr::off(SP, at))?;
    }
    // x16 holds the linear address, which the lookup may still want; x17 has the answer.
    a.ldr(Width::X, X16, Addr::off(SP, 128))?;
    a.add_imm(Size::X, SP, SP, MISS_FRAME)?;
    let refused = a.label();
    a.cbnz(Size::X, X17, refused)?;
    a.ret(X30);
    a.bind(refused)?;
    a.b(give_up)?;
    Ok(start)
}

fn write(a: &mut Asm) -> Result<(usize, usize, usize)> {
    let field = |offset: usize| Addr::off(X28, offset as i64);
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
    a.ldr(Width::X, SAVED, field(offset_of!(Context, flags)))?;
    a.mov_imm(Size::X, TAG, STATUS)?;
    a.logic(Logic::Bic, Size::X, TABLE, SAVED, TAG, Shift::Lsl, 0)?;
    a.str(Width::X, TABLE, field(offset_of!(Context, flags)))?;
    a.logic(Logic::And, Size::X, SAVED, SAVED, TAG, Shift::Lsl, 0)?;
    a.ldr(Width::X, TAG, field(offset_of!(Context, left)))?;
    a.logic(Logic::Orr, Size::X, SAVED, TAG, SAVED, Shift::Lsl, FLAGS_AT)?;
    a.ldr(Width::X, TABLE, field(offset_of!(Context, rows)))?;
    a.blr(X17);

    let leave = a.here();
    let out = a.label();
    a.bind(out)?;
    a.field(Field::Ubfx, Size::X, TAG, SAVED, 0, SPENT)?;
    a.str(Width::X, TAG, field(offset_of!(Context, left)))?;
    a.shift_imm(ShiftImm::Lsr, Size::X, TAG, SAVED, FLAGS_AT)?;
    a.str(Width::X, TAG, field(offset_of!(Context, status)))?;
    a.str(Width::X, FIRST, field(offset_of!(Context, first)))?;
    a.str(Width::X, SECOND, field(offset_of!(Context, second)))?;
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
    let miss = miss(a, out)?;
    Ok((enter, leave, miss))
}

pub fn glue() -> Glue {
    let mut a = Asm::new();
    let written = write(&mut a).and_then(|places| Ok((places, a.finish()?)));
    let ((enter, leave, miss), words) = written.expect("every form in the glue can be encoded");
    let mut words = words;
    let settle = 4 * words.len();
    words.extend(emit::settle().expect("every form of it can be encoded"));
    Glue { words, enter, leave, miss: Some(miss), settle }
}
