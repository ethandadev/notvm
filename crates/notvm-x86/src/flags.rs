//! The arithmetic flags, computed from operands and results. `size` is 1, 2, 4 or 8 bytes, and
//! every value passed in or returned is cut to it.
//!
//! Where the manuals leave a flag undefined, what is set here is a choice and nothing may rely on it.

pub const CF: u64 = 1 << 0;
pub const PF: u64 = 1 << 2;
pub const AF: u64 = 1 << 4;
pub const ZF: u64 = 1 << 6;
pub const SF: u64 = 1 << 7;
pub const TF: u64 = 1 << 8;
pub const IF: u64 = 1 << 9;
pub const DF: u64 = 1 << 10;
pub const OF: u64 = 1 << 11;
pub const IOPL: u64 = 3 << 12;
pub const NT: u64 = 1 << 14;
pub const RF: u64 = 1 << 16;
pub const VM: u64 = 1 << 17;
pub const AC: u64 = 1 << 18;
pub const ID: u64 = 1 << 21;

/// The six flags arithmetic sets.
pub const STATUS: u64 = CF | PF | AF | ZF | SF | OF;

pub const fn mask(size: u8) -> u64 {
    u64::MAX >> (64 - 8 * size as u32)
}

pub const fn sign(size: u8) -> u64 {
    1 << (8 * size as u32 - 1)
}

/// `value` of `size` bytes as a signed number.
pub const fn extend(value: u64, size: u8) -> i64 {
    let shift = 64 - 8 * size as u32;
    (value << shift) as i64 >> shift
}

fn when(condition: bool, flag: u64) -> u64 {
    if condition {
        flag
    } else {
        0
    }
}

/// Put `value` in the flags that `which` names, leaving the others.
pub fn put(flags: &mut u64, which: u64, value: u64) {
    *flags = *flags & !which | value & which;
}

/// ZF, SF and PF of a result.
pub fn result(r: u64, size: u8) -> u64 {
    let r = r & mask(size);
    when(r == 0, ZF) | when(r & sign(size) != 0, SF) | when((r as u8).count_ones().is_multiple_of(2), PF)
}

/// `a + b + carry`, and all six flags.
pub fn add(a: u64, b: u64, carry: bool, size: u8) -> (u64, u64) {
    let (a, b) = (a & mask(size), b & mask(size));
    let wide = u128::from(a) + u128::from(b) + u128::from(carry);
    let r = wide as u64 & mask(size);
    let f = result(r, size)
        | when(wide > u128::from(mask(size)), CF)
        | when((a ^ r) & (b ^ r) & sign(size) != 0, OF)
        | when((a ^ b ^ r) & 0x10 != 0, AF);
    (r, f)
}

/// `a - b - borrow`, and all six flags.
pub fn sub(a: u64, b: u64, borrow: bool, size: u8) -> (u64, u64) {
    let (a, b) = (a & mask(size), b & mask(size));
    let r = a.wrapping_sub(b).wrapping_sub(u64::from(borrow)) & mask(size);
    let f = result(r, size)
        | when(u128::from(a) < u128::from(b) + u128::from(borrow), CF)
        | when((a ^ b) & (a ^ r) & sign(size) != 0, OF)
        | when((a ^ b ^ r) & 0x10 != 0, AF);
    (r, f)
}

/// The flags of AND, OR, XOR and TEST: CF and OF clear, AF undefined.
pub fn logic(r: u64, size: u8) -> u64 {
    result(r, size)
}

/// Whether condition `cc`, the low four bits of a Jcc's opcode, holds.
pub fn condition(cc: u8, flags: u64) -> bool {
    let set = |f: u64| flags & f != 0;
    let holds = match cc >> 1 {
        0 => set(OF),
        1 => set(CF),
        2 => set(ZF),
        3 => set(CF) || set(ZF),
        4 => set(SF),
        5 => set(PF),
        6 => set(SF) != set(OF),
        _ => set(ZF) || set(SF) != set(OF),
    };
    holds != (cc & 1 != 0)
}

/// What a shift or rotate left: the result, the new flags and which of them it changed.
pub struct Shifted {
    pub value: u64,
    pub flags: u64,
    pub changed: u64,
}

/// Which shift or rotate, as group 2 numbers them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shift {
    Rol,
    Ror,
    Rcl,
    Rcr,
    Shl,
    Shr,
    Sar,
}

/// Shift or rotate `value` by `count` (the raw count; it is masked here), with CF coming in.
pub fn shift(kind: Shift, value: u64, count: u64, carry: bool, size: u8) -> Shifted {
    let bits = 8 * u32::from(size);
    let v = value & mask(size);
    let count = (count & if size == 8 { 63 } else { 31 }) as u32;
    let none = Shifted { value: v, flags: 0, changed: 0 };
    if count == 0 {
        return none;
    }
    let top = |x: u64| x & sign(size) != 0;
    let second = |x: u64| x & (sign(size) >> 1) != 0;
    match kind {
        Shift::Rol | Shift::Ror => {
            let by = count % bits;
            let r = match (by, kind) {
                (0, _) => v,
                (_, Shift::Rol) => (v << by | v >> (bits - by)) & mask(size),
                _ => (v >> by | v << (bits - by)) & mask(size),
            };
            // OF is defined for a count of 1.
            let (cf, of) =
                if kind == Shift::Rol { (r & 1 != 0, top(r) != (r & 1 != 0)) } else { (top(r), top(r) != second(r)) };
            Shifted { value: r, flags: when(cf, CF) | when(of, OF), changed: CF | OF }
        }
        Shift::Rcl | Shift::Rcr => {
            // A rotate of the value and CF together, `bits + 1` long.
            let by = count % (bits + 1);
            let wide = u128::from(v) | u128::from(carry) << bits;
            let all = (1u128 << (bits + 1)) - 1;
            let turned = match (by, kind) {
                (0, _) => wide,
                (_, Shift::Rcl) => (wide << by | wide >> (bits + 1 - by)) & all,
                _ => (wide >> by | wide << (bits + 1 - by)) & all,
            };
            let r = turned as u64 & mask(size);
            let cf = turned >> bits != 0;
            let of = if kind == Shift::Rcl { top(r) != cf } else { top(r) != second(r) };
            Shifted { value: r, flags: when(cf, CF) | when(of, OF), changed: CF | OF }
        }
        Shift::Shl | Shift::Shr | Shift::Sar => {
            let (r, cf, of) = match kind {
                Shift::Shl => {
                    let wide = u128::from(v) << count;
                    let r = wide as u64 & mask(size);
                    let cf = wide >> bits & 1 != 0;
                    (r, cf, top(r) != cf)
                }
                Shift::Shr => (v >> count, v >> (count - 1) & 1 != 0, top(v)),
                _ => {
                    let s = extend(v, size);
                    ((s >> count) as u64 & mask(size), s >> (count - 1) & 1 != 0, false)
                }
            };
            let flags = result(r, size) | when(cf, CF) | when(of, OF);
            Shifted { value: r, flags, changed: STATUS }
        }
    }
}

/// SHLD (`left`) or SHRD: `value` shifted, filled from `fill`. A count above the operand's width,
/// which only 16 bits can have, is undefined.
pub fn double_shift(left: bool, value: u64, fill: u64, count: u64, size: u8) -> Shifted {
    let bits = 8 * u32::from(size);
    let (v, fill) = (value & mask(size), fill & mask(size));
    let count = (count & if size == 8 { 63 } else { 31 }) as u32;
    if count == 0 {
        return Shifted { value: v, flags: 0, changed: 0 };
    }
    // Three copies end to end give the 16-bit forms with long counts what Intel's processors give.
    let (r, cf) = if left {
        let r = match count {
            c if c <= bits => (u128::from(v) << c | u128::from(fill) >> (bits - c)) as u64,
            c => (u128::from(fill) << (c - bits) | u128::from(v) >> (2 * bits - c)) as u64,
        };
        let cf = if count <= bits { v >> (bits - count) & 1 } else { fill >> (2 * bits - count) & 1 };
        (r & mask(size), cf != 0)
    } else {
        let r = match count {
            c if c <= bits => (u128::from(v) >> c | u128::from(fill) << (bits - c)) as u64,
            c => (u128::from(fill) >> (c - bits) | u128::from(v) << (2 * bits - c)) as u64,
        };
        let cf = if count <= bits { v >> (count - 1) & 1 } else { fill >> (count - bits - 1) & 1 };
        (r & mask(size), cf != 0)
    };
    let of = (r ^ v) & sign(size) != 0;
    Shifted { value: r, flags: result(r, size) | when(cf, CF) | when(of, OF), changed: STATUS }
}
