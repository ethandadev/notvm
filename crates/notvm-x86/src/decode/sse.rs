//! The SIMD instructions: MMX, SSE to SSE4.2, AES and carry-less multiply, with CRC32 and the few
//! system-like ones that came with SSE (MXCSR, FXSAVE, the fences and the prefetches).
//!
//! An instruction here has [`Op::Simd`] and says which one it is in [`Insn::vector`]. An encoding
//! that is read for its length but is none of these has no `vector`: an SSE4.2 processor answers it
//! with #UD.
//!
//! [`Insn::vector`]: crate::insn::Insn::vector

use super::modrm::{ModRm, Rm};
use super::{Decoder, Stop};
use crate::insn::{Op, Operand};

macro_rules! names {
    ($($v:ident = $name:literal,)*) => {
        /// What a SIMD instruction does. The element type of a floating-point one is its [`Shape`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum V { $($v,)* }
        impl V {
            fn base(self) -> &'static str {
                match self { $(V::$v => $name,)* }
            }
        }
    };
}

names! {
    // Moves.
    Movu = "movu", Mova = "mova", Movnt = "movnt", Movs = "mov", Movl = "movl", Movh = "movh",
    Movhlps = "movhlps", Movlhps = "movlhps", Movsldup = "movsldup", Movshdup = "movshdup",
    Movddup = "movddup", Movd = "movd", Movq = "movq", Movdqa = "movdqa", Movdqu = "movdqu",
    Movntdq = "movntdq", Movntdqa = "movntdqa", Movntq = "movntq", Lddqu = "lddqu",
    Movq2dq = "movq2dq", Movdq2q = "movdq2q", Movmsk = "movmsk", Pmovmskb = "pmovmskb",
    Maskmovq = "maskmovq", Maskmovdqu = "maskmovdqu",
    // Floating point.
    Add = "add", Mul = "mul", Sub = "sub", Min = "min", Div = "div", Max = "max", Sqrt = "sqrt",
    Rsqrt = "rsqrt", Rcp = "rcp", And = "and", Andn = "andn", Or = "or", Xor = "xor", Cmp = "cmp",
    Ucomi = "ucomi", Comi = "comi", Unpckl = "unpckl", Unpckh = "unpckh", Shuf = "shuf",
    Hadd = "hadd", Hsub = "hsub", Addsub = "addsub", Round = "round", Blend = "blend",
    Blendv = "blendv", Dp = "dp", Insertps = "insertps", Extractps = "extractps",
    // Conversions.
    Cvtpi2ps = "cvtpi2ps", Cvtpi2pd = "cvtpi2pd", Cvtsi2ss = "cvtsi2ss", Cvtsi2sd = "cvtsi2sd",
    Cvttps2pi = "cvttps2pi", Cvttpd2pi = "cvttpd2pi", Cvttss2si = "cvttss2si", Cvttsd2si = "cvttsd2si",
    Cvtps2pi = "cvtps2pi", Cvtpd2pi = "cvtpd2pi", Cvtss2si = "cvtss2si", Cvtsd2si = "cvtsd2si",
    Cvtps2pd = "cvtps2pd", Cvtpd2ps = "cvtpd2ps", Cvtss2sd = "cvtss2sd", Cvtsd2ss = "cvtsd2ss",
    Cvtdq2ps = "cvtdq2ps", Cvtps2dq = "cvtps2dq", Cvttps2dq = "cvttps2dq", Cvttpd2dq = "cvttpd2dq",
    Cvtdq2pd = "cvtdq2pd", Cvtpd2dq = "cvtpd2dq",
    // Integers.
    Punpcklbw = "punpcklbw", Punpcklwd = "punpcklwd", Punpckldq = "punpckldq", Packsswb = "packsswb",
    Pcmpgtb = "pcmpgtb", Pcmpgtw = "pcmpgtw", Pcmpgtd = "pcmpgtd", Packuswb = "packuswb",
    Punpckhbw = "punpckhbw", Punpckhwd = "punpckhwd", Punpckhdq = "punpckhdq", Packssdw = "packssdw",
    Punpcklqdq = "punpcklqdq", Punpckhqdq = "punpckhqdq", Pshufw = "pshufw", Pshufd = "pshufd",
    Pshufhw = "pshufhw", Pshuflw = "pshuflw", Pcmpeqb = "pcmpeqb", Pcmpeqw = "pcmpeqw",
    Pcmpeqd = "pcmpeqd", Emms = "emms", Pinsrw = "pinsrw", Pextrw = "pextrw",
    Psrlw = "psrlw", Psrld = "psrld", Psrlq = "psrlq", Paddq = "paddq", Pmullw = "pmullw",
    Psubusb = "psubusb", Psubusw = "psubusw", Pminub = "pminub", Pand = "pand", Paddusb = "paddusb",
    Paddusw = "paddusw", Pmaxub = "pmaxub", Pandn = "pandn", Pavgb = "pavgb", Psraw = "psraw",
    Psrad = "psrad", Pavgw = "pavgw", Pmulhuw = "pmulhuw", Pmulhw = "pmulhw", Psubsb = "psubsb",
    Psubsw = "psubsw", Pminsw = "pminsw", Por = "por", Paddsb = "paddsb", Paddsw = "paddsw",
    Pmaxsw = "pmaxsw", Pxor = "pxor", Psllw = "psllw", Pslld = "pslld", Psllq = "psllq",
    Pmuludq = "pmuludq", Pmaddwd = "pmaddwd", Psadbw = "psadbw", Psubb = "psubb", Psubw = "psubw",
    Psubd = "psubd", Psubq = "psubq", Paddb = "paddb", Paddw = "paddw", Paddd = "paddd",
    Psrldq = "psrldq", Pslldq = "pslldq",
    Pshufb = "pshufb", Phaddw = "phaddw", Phaddd = "phaddd", Phaddsw = "phaddsw",
    Pmaddubsw = "pmaddubsw", Phsubw = "phsubw", Phsubd = "phsubd", Phsubsw = "phsubsw",
    Psignb = "psignb", Psignw = "psignw", Psignd = "psignd", Pmulhrsw = "pmulhrsw",
    Pabsb = "pabsb", Pabsw = "pabsw", Pabsd = "pabsd", Palignr = "palignr",
    Pblendvb = "pblendvb", Ptest = "ptest", Pmovsxbw = "pmovsxbw", Pmovsxbd = "pmovsxbd",
    Pmovsxbq = "pmovsxbq", Pmovsxwd = "pmovsxwd", Pmovsxwq = "pmovsxwq", Pmovsxdq = "pmovsxdq",
    Pmovzxbw = "pmovzxbw", Pmovzxbd = "pmovzxbd", Pmovzxbq = "pmovzxbq", Pmovzxwd = "pmovzxwd",
    Pmovzxwq = "pmovzxwq", Pmovzxdq = "pmovzxdq", Pmuldq = "pmuldq", Pcmpeqq = "pcmpeqq",
    Packusdw = "packusdw", Pcmpgtq = "pcmpgtq", Pminsb = "pminsb", Pminsd = "pminsd",
    Pminuw = "pminuw", Pminud = "pminud", Pmaxsb = "pmaxsb", Pmaxsd = "pmaxsd", Pmaxuw = "pmaxuw",
    Pmaxud = "pmaxud", Pmulld = "pmulld", Phminposuw = "phminposuw", Pblendw = "pblendw",
    Pextrb = "pextrb", Pextrd = "pextrd", Pextrq = "pextrq", Pinsrb = "pinsrb",
    Pinsrd = "pinsrd", Pinsrq = "pinsrq", Mpsadbw = "mpsadbw",
    Pcmpestrm = "pcmpestrm", Pcmpestri = "pcmpestri", Pcmpistrm = "pcmpistrm", Pcmpistri = "pcmpistri",
    // AES, carry-less multiply, CRC.
    Aesimc = "aesimc", Aesenc = "aesenc", Aesenclast = "aesenclast", Aesdec = "aesdec",
    Aesdeclast = "aesdeclast", Aeskeygenassist = "aeskeygenassist", Pclmulqdq = "pclmulqdq",
    Crc32 = "crc32",
    // What came with SSE and works on no register of its own.
    Fxsave = "fxsave", Fxrstor = "fxrstor", Ldmxcsr = "ldmxcsr", Stmxcsr = "stmxcsr",
    Lfence = "lfence", Mfence = "mfence", Sfence = "sfence", Clflush = "clflush",
    Prefetchnta = "prefetchnta", Prefetcht0 = "prefetcht0", Prefetcht1 = "prefetcht1",
    Prefetcht2 = "prefetcht2",
}

/// The elements of a floating-point instruction: packed or scalar, single or double.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Ps,
    Pd,
    Ss,
    Sd,
    /// The name says it all.
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vector {
    pub op: V,
    pub shape: Shape,
}

impl Vector {
    /// The mnemonic, as the name and then the shape's two letters.
    pub fn name(self) -> (&'static str, &'static str) {
        let shape = match self.shape {
            Shape::Ps => "ps",
            Shape::Pd => "pd",
            Shape::Ss => "ss",
            Shape::Sd => "sd",
            Shape::None => "",
        };
        (self.op.base(), shape)
    }
}

/// Where an operand is encoded, and how many bytes of memory it is.
#[derive(Clone, Copy)]
enum At {
    /// XMM by the reg field.
    X,
    /// XMM or memory by r/m.
    W(u8),
    /// XMM by r/m.
    U,
    /// MMX by the reg field.
    P,
    /// MMX or memory by r/m.
    Q(u8),
    /// MMX by r/m.
    N,
    /// A general register by the reg field.
    G(u8),
    /// A general register of the first size, or memory of the second, by r/m.
    E(u8, u8),
    /// Memory by r/m.
    M(u8),
    Nothing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Prefix {
    Np,
    P66,
    F3,
    F2,
}

/// F2 and F3 choose before 66 does.
fn prefix(d: &Decoder) -> Prefix {
    match d.out.rep {
        Some(0xf3) => Prefix::F3,
        Some(_) => Prefix::F2,
        None if d.osize_prefix => Prefix::P66,
        None => Prefix::Np,
    }
}

/// A general register's width where REX.W chooses it: 66 is taken as part of the opcode.
fn gpr(d: &Decoder) -> u8 {
    if d.rex & 8 != 0 {
        8
    } else {
        4
    }
}

struct Row {
    op: V,
    shape: Shape,
    first: At,
    second: At,
}

fn row(op: V, first: At, second: At) -> Option<Row> {
    Some(Row { op, shape: Shape::None, first, second })
}

fn shaped(op: V, shape: Shape, first: At, second: At) -> Option<Row> {
    Some(Row { op, shape, first, second })
}

/// The arithmetic that has all four shapes, or some of them.
fn arithmetic(op: V, p: Prefix) -> Option<Row> {
    let (shape, size) = match p {
        Prefix::Np => (Shape::Ps, 16),
        Prefix::P66 => (Shape::Pd, 16),
        Prefix::F3 => (Shape::Ss, 4),
        Prefix::F2 => (Shape::Sd, 8),
    };
    shaped(op, shape, At::X, At::W(size))
}

/// The same, packed only.
fn packed(op: V, p: Prefix) -> Option<Row> {
    matches!(p, Prefix::Np | Prefix::P66).then(|| arithmetic(op, p)).flatten()
}

/// The integer instructions that MMX has and SSE2 widened.
fn integer(opcode: u8) -> Option<V> {
    use V::*;
    Some(match opcode {
        0x60 => Punpcklbw,
        0x61 => Punpcklwd,
        0x62 => Punpckldq,
        0x63 => Packsswb,
        0x64 => Pcmpgtb,
        0x65 => Pcmpgtw,
        0x66 => Pcmpgtd,
        0x67 => Packuswb,
        0x68 => Punpckhbw,
        0x69 => Punpckhwd,
        0x6a => Punpckhdq,
        0x6b => Packssdw,
        0x74 => Pcmpeqb,
        0x75 => Pcmpeqw,
        0x76 => Pcmpeqd,
        0xd1 => Psrlw,
        0xd2 => Psrld,
        0xd3 => Psrlq,
        0xd4 => Paddq,
        0xd5 => Pmullw,
        0xd8 => Psubusb,
        0xd9 => Psubusw,
        0xda => Pminub,
        0xdb => Pand,
        0xdc => Paddusb,
        0xdd => Paddusw,
        0xde => Pmaxub,
        0xdf => Pandn,
        0xe0 => Pavgb,
        0xe1 => Psraw,
        0xe2 => Psrad,
        0xe3 => Pavgw,
        0xe4 => Pmulhuw,
        0xe5 => Pmulhw,
        0xe8 => Psubsb,
        0xe9 => Psubsw,
        0xea => Pminsw,
        0xeb => Por,
        0xec => Paddsb,
        0xed => Paddsw,
        0xee => Pmaxsw,
        0xef => Pxor,
        0xf1 => Psllw,
        0xf2 => Pslld,
        0xf3 => Psllq,
        0xf4 => Pmuludq,
        0xf5 => Pmaddwd,
        0xf6 => Psadbw,
        0xf8 => Psubb,
        0xf9 => Psubw,
        0xfa => Psubd,
        0xfb => Psubq,
        0xfc => Paddb,
        0xfd => Paddw,
        0xfe => Paddd,
        _ => return None,
    })
}

/// The 0F map.
fn two(opcode: u8, p: Prefix, m: &ModRm, w: u8) -> Option<Row> {
    use At::*;
    use Prefix::{Np, F2, F3, P66};
    use Shape::{Pd, Ps, Sd, Ss};
    use V::*;
    let memory = m.rm.is_memory();
    if let Some(op) = integer(opcode) {
        return match p {
            // The low unpacks read only half.
            Np => row(op, P, Q(if (0x60..=0x62).contains(&opcode) { 4 } else { 8 })),
            P66 => row(op, X, W(16)),
            _ => None,
        };
    }
    let single = p == Np;
    let both = matches!(p, Np | P66);
    let shape = if single { Ps } else { Pd };
    match (opcode, p) {
        (0x10, Np | P66) => shaped(Movu, shape, X, W(16)),
        (0x11, Np | P66) => shaped(Movu, shape, W(16), X),
        (0x10, F3) => shaped(Movs, Ss, X, W(4)),
        (0x11, F3) => shaped(Movs, Ss, W(4), X),
        (0x10, F2) => shaped(Movs, Sd, X, W(8)),
        (0x11, F2) => shaped(Movs, Sd, W(8), X),
        (0x12, Np) if !memory => row(Movhlps, X, U),
        (0x12, Np | P66) => shaped(Movl, shape, X, M(8)),
        (0x12, F3) => row(Movsldup, X, W(16)),
        (0x12, F2) => row(Movddup, X, W(8)),
        (0x13, Np | P66) => shaped(Movl, shape, M(8), X),
        (0x14, _) => packed(Unpckl, p),
        (0x15, _) => packed(Unpckh, p),
        (0x16, Np) if !memory => row(Movlhps, X, U),
        (0x16, Np | P66) => shaped(Movh, shape, X, M(8)),
        (0x16, F3) => row(Movshdup, X, W(16)),
        (0x17, Np | P66) => shaped(Movh, shape, M(8), X),
        (0x28, Np | P66) => shaped(Mova, shape, X, W(16)),
        (0x29, Np | P66) => shaped(Mova, shape, W(16), X),
        (0x2a, Np) => row(Cvtpi2ps, X, Q(8)),
        (0x2a, P66) => row(Cvtpi2pd, X, Q(8)),
        (0x2a, F3) => row(Cvtsi2ss, X, E(w, w)),
        (0x2a, F2) => row(Cvtsi2sd, X, E(w, w)),
        (0x2b, Np | P66) => shaped(Movnt, shape, M(16), X),
        (0x2c, Np) => row(Cvttps2pi, P, W(8)),
        (0x2c, P66) => row(Cvttpd2pi, P, W(16)),
        (0x2c, F3) => row(Cvttss2si, G(w), W(4)),
        (0x2c, F2) => row(Cvttsd2si, G(w), W(8)),
        (0x2d, Np) => row(Cvtps2pi, P, W(8)),
        (0x2d, P66) => row(Cvtpd2pi, P, W(16)),
        (0x2d, F3) => row(Cvtss2si, G(w), W(4)),
        (0x2d, F2) => row(Cvtsd2si, G(w), W(8)),
        (0x2e, Np) => shaped(Ucomi, Ss, X, W(4)),
        (0x2e, P66) => shaped(Ucomi, Sd, X, W(8)),
        (0x2f, Np) => shaped(Comi, Ss, X, W(4)),
        (0x2f, P66) => shaped(Comi, Sd, X, W(8)),
        (0x50, Np | P66) => shaped(Movmsk, shape, G(4), U),
        (0x51, _) => arithmetic(Sqrt, p),
        (0x52, Np) => arithmetic(Rsqrt, p),
        (0x52, F3) => arithmetic(Rsqrt, p),
        (0x53, Np) => arithmetic(Rcp, p),
        (0x53, F3) => arithmetic(Rcp, p),
        (0x54, _) => packed(And, p),
        (0x55, _) => packed(Andn, p),
        (0x56, _) => packed(Or, p),
        (0x57, _) => packed(Xor, p),
        (0x58, _) => arithmetic(Add, p),
        (0x59, _) => arithmetic(Mul, p),
        (0x5a, Np) => row(Cvtps2pd, X, W(8)),
        (0x5a, P66) => row(Cvtpd2ps, X, W(16)),
        (0x5a, F3) => row(Cvtss2sd, X, W(4)),
        (0x5a, F2) => row(Cvtsd2ss, X, W(8)),
        (0x5b, Np) => row(Cvtdq2ps, X, W(16)),
        (0x5b, P66) => row(Cvtps2dq, X, W(16)),
        (0x5b, F3) => row(Cvttps2dq, X, W(16)),
        (0x5c, _) => arithmetic(Sub, p),
        (0x5d, _) => arithmetic(Min, p),
        (0x5e, _) => arithmetic(Div, p),
        (0x5f, _) => arithmetic(Max, p),
        (0x6c, P66) => row(Punpcklqdq, X, W(16)),
        (0x6d, P66) => row(Punpckhqdq, X, W(16)),
        (0x6e, Np) => row(if w == 8 { Movq } else { Movd }, P, E(w, w)),
        (0x6e, P66) => row(if w == 8 { Movq } else { Movd }, X, E(w, w)),
        (0x6f, Np) => row(Movq, P, Q(8)),
        (0x6f, P66) => row(Movdqa, X, W(16)),
        (0x6f, F3) => row(Movdqu, X, W(16)),
        (0x70, Np) => row(Pshufw, P, Q(8)),
        (0x70, P66) => row(Pshufd, X, W(16)),
        (0x70, F3) => row(Pshufhw, X, W(16)),
        (0x70, F2) => row(Pshuflw, X, W(16)),
        (0x71..=0x73, _) if both && !memory => {
            let op = match (opcode, m.group) {
                (0x71, 2) => Psrlw,
                (0x71, 4) => Psraw,
                (0x71, 6) => Psllw,
                (0x72, 2) => Psrld,
                (0x72, 4) => Psrad,
                (0x72, 6) => Pslld,
                (0x73, 2) => Psrlq,
                (0x73, 6) => Psllq,
                (0x73, 3) if p == P66 => Psrldq,
                (0x73, 7) if p == P66 => Pslldq,
                _ => return None,
            };
            row(op, if single { N } else { U }, Nothing)
        }
        (0x77, Np) => row(Emms, Nothing, Nothing),
        (0x7c, P66) => shaped(Hadd, Pd, X, W(16)),
        (0x7c, F2) => shaped(Hadd, Ps, X, W(16)),
        (0x7d, P66) => shaped(Hsub, Pd, X, W(16)),
        (0x7d, F2) => shaped(Hsub, Ps, X, W(16)),
        (0x7e, Np) => row(if w == 8 { Movq } else { Movd }, E(w, w), P),
        (0x7e, P66) => row(if w == 8 { Movq } else { Movd }, E(w, w), X),
        (0x7e, F3) => row(Movq, X, W(8)),
        (0x7f, Np) => row(Movq, Q(8), P),
        (0x7f, P66) => row(Movdqa, W(16), X),
        (0x7f, F3) => row(Movdqu, W(16), X),
        (0xc2, _) => arithmetic(Cmp, p),
        (0xc4, Np) => row(Pinsrw, P, E(4, 2)),
        (0xc4, P66) => row(Pinsrw, X, E(4, 2)),
        (0xc5, Np) => row(Pextrw, G(4), N),
        (0xc5, P66) => row(Pextrw, G(4), U),
        (0xc6, _) => packed(Shuf, p),
        (0xd0, P66) => shaped(Addsub, Pd, X, W(16)),
        (0xd0, F2) => shaped(Addsub, Ps, X, W(16)),
        (0xd6, P66) => row(Movq, W(8), X),
        (0xd6, F3) => row(Movq2dq, X, N),
        (0xd6, F2) => row(Movdq2q, P, U),
        (0xd7, Np) => row(Pmovmskb, G(4), N),
        (0xd7, P66) => row(Pmovmskb, G(4), U),
        (0xe6, P66) => row(Cvttpd2dq, X, W(16)),
        (0xe6, F3) => row(Cvtdq2pd, X, W(8)),
        (0xe6, F2) => row(Cvtpd2dq, X, W(16)),
        (0xe7, Np) => row(Movntq, M(8), P),
        (0xe7, P66) => row(Movntdq, M(16), X),
        (0xf0, F2) => row(Lddqu, X, M(16)),
        (0xf7, Np) => row(Maskmovq, P, N),
        (0xf7, P66) => row(Maskmovdqu, X, U),
        _ => None,
    }
}

/// The 0F38 map.
fn three_38(opcode: u8, p: Prefix, w: u8, opsize: u8) -> Option<Row> {
    use At::*;
    use Prefix::{Np, F2, P66};
    use Shape::{Pd, Ps};
    use V::*;
    // SSSE3: in MMX and XMM forms.
    let ssse3 = match opcode {
        0x00 => Some(Pshufb),
        0x01 => Some(Phaddw),
        0x02 => Some(Phaddd),
        0x03 => Some(Phaddsw),
        0x04 => Some(Pmaddubsw),
        0x05 => Some(Phsubw),
        0x06 => Some(Phsubd),
        0x07 => Some(Phsubsw),
        0x08 => Some(Psignb),
        0x09 => Some(Psignw),
        0x0a => Some(Psignd),
        0x0b => Some(Pmulhrsw),
        0x1c => Some(Pabsb),
        0x1d => Some(Pabsw),
        0x1e => Some(Pabsd),
        _ => None,
    };
    if let Some(op) = ssse3 {
        return match p {
            Np => row(op, P, Q(8)),
            P66 => row(op, X, W(16)),
            _ => None,
        };
    }
    if p == F2 {
        return match opcode {
            0xf0 => row(Crc32, G(w), E(1, 1)),
            0xf1 => row(Crc32, G(w), E(opsize, opsize)),
            _ => None,
        };
    }
    if p != P66 {
        return None;
    }
    let (op, size) = match opcode {
        0x10 => (Pblendvb, 16),
        0x14 => return shaped(Blendv, Ps, X, W(16)),
        0x15 => return shaped(Blendv, Pd, X, W(16)),
        0x17 => (Ptest, 16),
        0x20 => (Pmovsxbw, 8),
        0x21 => (Pmovsxbd, 4),
        0x22 => (Pmovsxbq, 2),
        0x23 => (Pmovsxwd, 8),
        0x24 => (Pmovsxwq, 4),
        0x25 => (Pmovsxdq, 8),
        0x28 => (Pmuldq, 16),
        0x29 => (Pcmpeqq, 16),
        0x2a => return row(Movntdqa, X, M(16)),
        0x2b => (Packusdw, 16),
        0x30 => (Pmovzxbw, 8),
        0x31 => (Pmovzxbd, 4),
        0x32 => (Pmovzxbq, 2),
        0x33 => (Pmovzxwd, 8),
        0x34 => (Pmovzxwq, 4),
        0x35 => (Pmovzxdq, 8),
        0x37 => (Pcmpgtq, 16),
        0x38 => (Pminsb, 16),
        0x39 => (Pminsd, 16),
        0x3a => (Pminuw, 16),
        0x3b => (Pminud, 16),
        0x3c => (Pmaxsb, 16),
        0x3d => (Pmaxsd, 16),
        0x3e => (Pmaxuw, 16),
        0x3f => (Pmaxud, 16),
        0x40 => (Pmulld, 16),
        0x41 => (Phminposuw, 16),
        0xdb => (Aesimc, 16),
        0xdc => (Aesenc, 16),
        0xdd => (Aesenclast, 16),
        0xde => (Aesdec, 16),
        0xdf => (Aesdeclast, 16),
        _ => return None,
    };
    row(op, X, W(size))
}

/// The 0F3A map. Every one takes a byte after the address.
fn three_3a(opcode: u8, p: Prefix, w: u8) -> Option<Row> {
    use At::*;
    use Prefix::{Np, P66};
    use Shape::{Pd, Ps, Sd, Ss};
    use V::*;
    if opcode == 0x0f && p == Np {
        return row(Palignr, P, Q(8));
    }
    if p != P66 {
        return None;
    }
    match opcode {
        0x08 => shaped(Round, Ps, X, W(16)),
        0x09 => shaped(Round, Pd, X, W(16)),
        0x0a => shaped(Round, Ss, X, W(4)),
        0x0b => shaped(Round, Sd, X, W(8)),
        0x0c => shaped(Blend, Ps, X, W(16)),
        0x0d => shaped(Blend, Pd, X, W(16)),
        0x0e => row(Pblendw, X, W(16)),
        0x0f => row(Palignr, X, W(16)),
        0x14 => row(Pextrb, E(w, 1), X),
        0x15 => row(Pextrw, E(w, 2), X),
        0x16 => row(if w == 8 { Pextrq } else { Pextrd }, E(w, w), X),
        0x17 => row(Extractps, E(w, 4), X),
        0x20 => row(Pinsrb, X, E(4, 1)),
        0x21 => row(Insertps, X, W(4)),
        0x22 => row(if w == 8 { Pinsrq } else { Pinsrd }, X, E(w, w)),
        0x40 => shaped(Dp, Ps, X, W(16)),
        0x41 => shaped(Dp, Pd, X, W(16)),
        0x42 => row(Mpsadbw, X, W(16)),
        0x44 => row(Pclmulqdq, X, W(16)),
        0x60 => row(Pcmpestrm, X, W(16)),
        0x61 => row(Pcmpestri, X, W(16)),
        0x62 => row(Pcmpistrm, X, W(16)),
        0x63 => row(Pcmpistri, X, W(16)),
        0xdf => row(Aeskeygenassist, X, W(16)),
        _ => None,
    }
}

/// 0F AE and 0F 18, which are not all SIMD: what is not is left as a system instruction.
fn groups(opcode: u8, p: Prefix, m: &ModRm) -> Option<Row> {
    use At::*;
    use V::*;
    if p != Prefix::Np {
        return None;
    }
    let memory = m.rm.is_memory();
    if opcode == 0x18 {
        let op = match m.group {
            0 => Prefetchnta,
            1 => Prefetcht0,
            2 => Prefetcht1,
            3 => Prefetcht2,
            _ => return None,
        };
        return if memory { row(op, M(1), Nothing) } else { None };
    }
    match (m.group, memory) {
        (0, true) => row(Fxsave, M(0), Nothing),
        (1, true) => row(Fxrstor, M(0), Nothing),
        (2, true) => row(Ldmxcsr, M(4), Nothing),
        (3, true) => row(Stmxcsr, M(4), Nothing),
        (7, true) => row(Clflush, M(1), Nothing),
        (5, false) => row(Lfence, Nothing, Nothing),
        (6, false) => row(Mfence, Nothing, Nothing),
        (7, false) => row(Sfence, Nothing, Nothing),
        _ => None,
    }
}

fn operand(d: &Decoder, m: &ModRm, at: At) -> Option<Operand> {
    let rex_b = (d.rex & 1) << 3;
    Some(match (at, m.rm) {
        (At::Nothing, _) => Operand::None,
        (At::X, _) => Operand::Xmm(m.reg),
        // REX does not extend the eight MMX registers.
        (At::P, _) => Operand::Mmx(m.group),
        (At::G(size), _) => Operand::Reg { n: m.reg, size },
        (At::W(_) | At::U, Rm::Reg(n)) => Operand::Xmm(n),
        (At::Q(_) | At::N, Rm::Reg(n)) => Operand::Mmx(n - rex_b),
        (At::E(1, _), Rm::Reg(n)) => d.register(n, 1),
        (At::E(size, _), Rm::Reg(n)) => Operand::Reg { n, size },
        (At::W(size) | At::Q(size) | At::E(_, size) | At::M(size), Rm::Mem(at)) => Operand::Mem { at, size },
        _ => return None,
    })
}

/// Fill in the instruction, if the row's operands can be encoded as they were.
fn fill(d: &mut Decoder, m: &ModRm, row: Option<Row>, imm: Option<u64>) -> bool {
    let Some(row) = row else { return false };
    let (Some(a), Some(b)) = (operand(d, m, row.first), operand(d, m, row.second)) else { return false };
    let mut operands = [a, b, imm.map_or(Operand::None, Operand::Imm)];
    // A shift by an immediate has no source register: the count is its second operand.
    if b == Operand::None && imm.is_some() {
        operands = [a, operands[2], b];
    }
    d.out.op = Op::Simd;
    d.out.operands = operands;
    d.out.vector = Some(Vector { op: row.op, shape: row.shape });
    true
}

/// An instruction of the 0F map that this file knows.
pub(super) fn decode(d: &mut Decoder, opcode: u8) -> Result<(), Stop> {
    let p = prefix(d);
    let none = ModRm { reg: 0, group: 0, rm: Rm::Reg(0) };
    let m = if opcode == 0x77 { none } else { d.modrm()? };
    let imm = if matches!(opcode, 0x70..=0x73 | 0xc2 | 0xc4..=0xc6) { Some(d.number(1)?) } else { None };
    if matches!(opcode, 0x18 | 0xae) {
        if !fill(d, &m, groups(opcode, p, &m), imm) {
            d.out.op = Op::System;
        }
    } else {
        let w = gpr(d);
        if !fill(d, &m, two(opcode, p, &m, w), imm) {
            d.out.op = Op::Simd;
        }
    }
    Ok(())
}

/// The 0F38 map, after those two bytes.
pub(super) fn map_38(d: &mut Decoder) -> Result<(), Stop> {
    let opcode = d.byte()?;
    let m = d.modrm()?;
    let row = three_38(opcode, prefix(d), gpr(d), d.out.opsize);
    if !fill(d, &m, row, None) {
        d.out.op = Op::Simd;
    }
    Ok(())
}

/// The 0F3A map, after those two bytes.
pub(super) fn map_3a(d: &mut Decoder) -> Result<(), Stop> {
    let opcode = d.byte()?;
    let m = d.modrm()?;
    let imm = d.number(1)?;
    let row = three_3a(opcode, prefix(d), gpr(d));
    if !fill(d, &m, row, Some(imm)) {
        d.out.op = Op::Simd;
    }
    Ok(())
}
