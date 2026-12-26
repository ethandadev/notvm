//! NEON with numbers: lanes, immediates and shifts.

use notvm_xlate::arm64::asm::*;

use crate::*;

const LANE: [&str; 4] = ["b", "h", "s", "d"];

fn arr_name(arr: Arr) -> &'static str {
    match arr {
        Arr::B8 => "8b",
        Arr::B16 => "16b",
        Arr::H4 => "4h",
        Arr::H8 => "8h",
        Arr::S2 => "2s",
        Arr::S4 => "4s",
        Arr::D1 => "1d",
        Arr::D2 => "2d",
    }
}

fn full(arr: Arr) -> bool {
    matches!(arr, Arr::B16 | Arr::H8 | Arr::S4 | Arr::D2)
}

fn wider(arr: Arr) -> &'static str {
    ["8h", "4s", "2d", "1q"][arr.lane() as usize]
}

fn esize(arr: Arr) -> u32 {
    8 << arr.lane() as u32
}

/// The lanes of a whole register, by number.
fn lanes(lane: Lane) -> u32 {
    16 >> lane as u32
}

/// Whether each byte is all zeros or all ones: then MOVI says it byte by byte, as clang does from `.2d`.
fn bytes_alike(value: u64) -> bool {
    value.to_le_bytes().iter().all(|&b| b == 0 || b == 0xff)
}

#[test]
fn immediates() {
    let mut t = Table::new("vec_imm");
    // Each byte in each place a vector MOVI or MVNI puts one.
    let mut values: Vec<(bool, u64)> = Vec::new();
    for byte in 0..=255u64 {
        let repeat = |half: u64, width: u32| (0..64).step_by(width as usize).fold(0, |v, at| v | half << at);
        values.push((false, repeat(byte, 8)));
        for at in [0, 8] {
            values.push((false, repeat(byte << at, 16)));
            values.push((false, repeat(!(byte << at) & 0xffff, 16)));
        }
        for at in [0, 8, 16, 24] {
            values.push((false, repeat(byte << at, 32)));
            values.push((false, repeat(!(byte << at) & 0xffff_ffff, 32)));
        }
        for at in [8, 16] {
            let msl = byte << at | ((1 << at) - 1);
            values.push((false, repeat(msl, 32)));
            values.push((false, repeat(!msl & 0xffff_ffff, 32)));
        }
        let each = (0..8).fold(0u64, |v, i| v | if byte >> i & 1 == 1 { 0xff << (8 * i) } else { 0 });
        values.push((true, each));
    }
    // As 64 bits of value, clang takes what one instruction can say; `d0` and `v0.2d` say so for any.
    for (_, value) in values {
        for (whole, register) in [(true, "v7.2d"), (false, "d7")] {
            // Only MOVI of all eight bytes has a 64-bit form clang writes from a number.
            if bytes_alike(value) {
                let text = format!("movi {register}, #{value:#018x}");
                t.case(&format!("movi.{}", u8::from(whole)), text, |a| a.movi(whole, V7, value));
            }
        }
    }
    for byte in 0..=255u64 {
        for (whole, b, h, s) in [(true, "16b", "8h", "4s"), (false, "8b", "4h", "2s")] {
            let q = u8::from(whole);
            let spread = |part: u64, width: u32| (0..64).step_by(width as usize).fold(0, |v, at| v | part << at);
            if byte != 0 && byte != 0xff {
                t.case(&format!("movi.b.{q}"), format!("movi v1.{b}, #{byte}"), |a| a.movi(whole, V1, spread(byte, 8)));
            }
            for at in [0, 8] {
                if !bytes_alike(spread(byte << at, 16)) {
                    let value = spread(byte << at, 16);
                    t.case(&format!("movi.h.{q}"), format!("movi v1.{h}, #{byte}, lsl #{at}"), |a| {
                        a.movi(whole, V1, value)
                    });
                    if byte != 0xff {
                        let value = !spread(byte << at, 16);
                        t.case(&format!("mvni.h.{q}"), format!("mvni v1.{h}, #{byte}, lsl #{at}"), |a| {
                            a.movi(whole, V1, value)
                        });
                    }
                }
            }
            for at in [0, 8, 16, 24] {
                if !bytes_alike(spread(byte << at, 32)) {
                    let value = spread(byte << at, 32);
                    t.case(&format!("movi.s.{q}"), format!("movi v1.{s}, #{byte}, lsl #{at}"), |a| {
                        a.movi(whole, V1, value)
                    });
                    // 0xff in one place is said by the eight byte mask too, but not its inverse.
                    let value = !spread(byte << at, 32);
                    if byte != 0xff {
                        t.case(&format!("mvni.s.{q}"), format!("mvni v1.{s}, #{byte}, lsl #{at}"), |a| {
                            a.movi(whole, V1, value)
                        });
                    }
                }
            }
            for at in [8, 16] {
                if byte != 0 && byte != 0xff {
                    let value = spread(byte << at | ((1 << at) - 1), 32);
                    t.case(&format!("movi.msl.{q}"), format!("movi v1.{s}, #{byte}, msl #{at}"), |a| {
                        a.movi(whole, V1, value)
                    });
                    t.case(&format!("mvni.msl.{q}"), format!("mvni v1.{s}, #{byte}, msl #{at}"), |a| {
                        a.movi(whole, V1, !value)
                    });
                }
            }
        }
    }
    for d in 0..32 {
        t.case("movi.r", format!("movi v{d}.2d, #0"), |a| a.movi(true, v(d), 0));
    }
    for value in [0x0102_0304_0506_0708, 0x0000_0001_0000_0002, 0x1234_1234_0000_0000, 0x00ff_00fe_00ff_00fe] {
        t.refuse_ours(&format!("movi {value:#x}"), |a| a.movi(true, V1, value));
    }
    for &arr in Arr::ALL {
        let name = arr_name(arr);
        for (mnemonic, clear) in [("orr", false), ("bic", true)] {
            let write = |a: &mut Asm, d: u8, byte, shift| a.vec_bits(clear, arr, v(d), byte, shift);
            if !matches!(arr.lane(), Lane::H | Lane::S) {
                t.refuse_ours("orr of bytes or doublewords", |a| write(a, 1, 1, 0));
                continue;
            }
            let form = format!("{mnemonic}.{name}");
            for shift in (0..esize(arr)).step_by(8) {
                for byte in [0, 1, 0x55, 0xaa, 0xff] {
                    let text = format!("{mnemonic} v1.{name}, #{byte}, lsl #{shift}");
                    t.case(&form, text, |a| write(a, 1, byte, shift));
                }
            }
            for d in 0..32 {
                t.case(&form, format!("{mnemonic} v{d}.{name}, #3"), |a| write(a, d, 3, 0));
            }
            for (byte, shift) in [(256, 0), (1, 4), (1, esize(arr))] {
                t.refuse(format!("{mnemonic} v1.{name}, #{byte}, lsl #{shift}"), |a| write(a, 1, byte, shift));
            }
        }
        let write = |a: &mut Asm, d: u8, value| a.vec_fmov_imm(arr, v(d), value);
        if matches!(arr, Arr::B8 | Arr::B16 | Arr::D1) {
            t.refuse(format!("fmov v1.{name}, #1.0"), |a| write(a, 1, 1.0));
            continue;
        }
        let form = format!("fmov.{name}");
        for sign in [1.0, -1.0] {
            for exponent in -3..=4 {
                for part in 16..32 {
                    let value = sign * f64::from(part) / 16.0 * 2f64.powi(exponent);
                    t.case(&form, format!("fmov v1.{name}, #{value:.7}"), |a| write(a, 1, value));
                }
            }
        }
        for d in 0..32 {
            t.case(&form, format!("fmov v{d}.{name}, #-2.5"), |a| write(a, d, -2.5));
        }
        t.refuse_ours("fmov of 0.1", |a| write(a, 1, 0.1));
    }
    t.finish();
}

#[test]
fn shifts() {
    let mut t = Table::new("vec_shift");
    for &arr in Arr::ALL {
        let name = arr_name(arr);
        for &op in VecShift::ALL {
            let mnemonic = lower(op);
            let left =
                matches!(op, VecShift::Shl | VecShift::Sli | VecShift::Sqshlu | VecShift::Sqshl | VecShift::Uqshl);
            let text = |d, n, by: u32| format!("{mnemonic} v{d}.{name}, v{n}.{name}, #{by}");
            let write = |a: &mut Asm, d: u8, n: u8, by| a.vec_shift(op, arr, v(d), v(n), by);
            if arr == Arr::D1 {
                t.refuse(text(1, 2, 1), |a| write(a, 1, 2, 1));
                continue;
            }
            let form = format!("{mnemonic}.{name}");
            let (from, to) = if left { (0, esize(arr) - 1) } else { (1, esize(arr)) };
            for by in from..=to {
                t.case(&form, text(1, 2, by), |a| write(a, 1, 2, by));
            }
            for [d, n] in sweep::<2>() {
                t.case(&form, text(d, n, 3), |a| write(a, d, n, 3));
            }
            t.refuse(text(1, 2, to + 1), |a| write(a, 1, 2, to + 1));
            if !left {
                t.refuse(text(1, 2, 0), |a| write(a, 1, 2, 0));
            }
        }
        let two = if full(arr) { "2" } else { "" };
        for &op in ShiftNarrow::ALL {
            let mnemonic = lower(op);
            let text = |d, n, by: u32| format!("{mnemonic}{two} v{d}.{name}, v{n}.{}, #{by}", wider(arr));
            let write = |a: &mut Asm, d: u8, n: u8, by| a.shift_narrow(op, arr, v(d), v(n), by);
            if arr.lane() == Lane::D {
                t.refuse(text(1, 2, 1), |a| write(a, 1, 2, 1));
                continue;
            }
            let form = format!("{mnemonic}.{name}");
            for by in 1..=esize(arr) {
                t.case(&form, text(1, 2, by), |a| write(a, 1, 2, by));
            }
            for [d, n] in sweep::<2>() {
                t.case(&form, text(d, n, 3), |a| write(a, d, n, 3));
            }
            t.refuse(text(1, 2, 0), |a| write(a, 1, 2, 0));
            t.refuse(text(1, 2, esize(arr) + 1), |a| write(a, 1, 2, esize(arr) + 1));
        }
        for &op in ShiftLong::ALL {
            let mnemonic = lower(op);
            let text = |d, n, by: u32| format!("{mnemonic}{two} v{d}.{}, v{n}.{name}, #{by}", wider(arr));
            let write = |a: &mut Asm, d: u8, n: u8, by| a.shift_long(op, arr, v(d), v(n), by);
            if arr.lane() == Lane::D {
                t.refuse(text(1, 2, 1), |a| write(a, 1, 2, 1));
                continue;
            }
            let form = format!("{mnemonic}.{name}");
            for by in 0..esize(arr) {
                t.case(&form, text(1, 2, by), |a| write(a, 1, 2, by));
            }
            for [d, n] in sweep::<2>() {
                t.case(&form, text(d, n, 3), |a| write(a, d, n, 3));
            }
            t.refuse(text(1, 2, esize(arr)), |a| write(a, 1, 2, esize(arr)));
        }
        for &op in VecFixed::ALL {
            let mnemonic = lower(op);
            let text = |d, n, by: u32| format!("{mnemonic} v{d}.{name}, v{n}.{name}, #{by}");
            let write = |a: &mut Asm, d: u8, n: u8, by| a.vec_fixed(op, arr, v(d), v(n), by);
            if arr.lane() == Lane::B || arr == Arr::D1 {
                t.refuse(text(1, 2, 1), |a| write(a, 1, 2, 1));
                continue;
            }
            let form = format!("{mnemonic}.{name}");
            for by in 1..=esize(arr) {
                t.case(&form, text(1, 2, by), |a| write(a, 1, 2, by));
            }
            for [d, n] in sweep::<2>() {
                t.case(&form, text(d, n, 3), |a| write(a, d, n, 3));
            }
            t.refuse(text(1, 2, 0), |a| write(a, 1, 2, 0));
            t.refuse(text(1, 2, esize(arr) + 1), |a| write(a, 1, 2, esize(arr) + 1));
        }
    }
    t.finish();
}

#[test]
fn elements() {
    let mut t = Table::new("vec_element");
    for &arr in Arr::ALL {
        let name = arr_name(arr);
        let lane = LANE[arr.lane() as usize];
        for &op in ByElement::ALL {
            let mnemonic = lower(op);
            let text = |d, n, m, i: u32| format!("{mnemonic} v{d}.{name}, v{n}.{name}, v{m}.{lane}[{i}]");
            let write = |a: &mut Asm, [d, n, m]: [u8; 3], i| a.by_element(op, arr, v(d), v(n), v(m), i);
            if write(&mut Asm::new(), [1, 2, 3], 0) == Err(Error::Form) {
                t.refuse(text(1, 2, 3, 0), |a| write(a, [1, 2, 3], 0));
                continue;
            }
            let form = format!("{mnemonic}.{name}");
            for i in 0..lanes(arr.lane()) {
                t.case(&form, text(1, 2, 3, i), |a| write(a, [1, 2, 3], i));
            }
            t.refuse(text(1, 2, 3, lanes(arr.lane())), |a| write(a, [1, 2, 3], lanes(arr.lane())));
            for r in sweep::<3>() {
                let [d, n, m] = r;
                if arr.lane() == Lane::H && m >= 16 {
                    t.refuse(text(d, n, m, 1), |a| write(a, r, 1));
                } else {
                    t.case(&form, text(d, n, m, 1), |a| write(a, r, 1));
                }
            }
        }
        // DUP, from a lane and from a general register.
        if arr == Arr::D1 {
            t.refuse("dup v1.1d, v2.d[0]".into(), |a| a.dup(arr, V1, V2, 0));
            t.refuse("dup v1.1d, x2".into(), |a| a.dup_from(arr, V1, X2));
            continue;
        }
        for i in 0..lanes(arr.lane()) {
            t.case(&format!("dup.{name}"), format!("dup v1.{name}, v2.{lane}[{i}]"), |a| a.dup(arr, V1, V2, i));
        }
        let past = lanes(arr.lane());
        t.refuse(format!("dup v1.{name}, v2.{lane}[{past}]"), |a| a.dup(arr, V1, V2, past));
        for [d, n] in sweep::<2>() {
            t.case(&format!("dup.{name}"), format!("dup v{d}.{name}, v{n}.{lane}[1]"), |a| {
                a.dup(arr, v(d % 32), v(n % 32), 1)
            });
        }
        let size = if arr == Arr::D2 { Size::X } else { Size::W };
        for [d, n] in sweep::<2>() {
            let text = format!("dup v{}.{name}, {}", d % 32, zr_name(size, n));
            t.case(&format!("dup.from.{name}"), text, |a| zr!(n, n => a.dup_from(arr, v(d % 32), n)));
        }
    }
    for &lane in Lane::ALL {
        let l = LANE[lane as usize];
        let count = lanes(lane);
        let size = if lane == Lane::D { Size::X } else { Size::W };
        for i in 0..count {
            t.case(&format!("mov.scalar.{l}"), format!("mov {l}1, v2.{l}[{i}]"), |a| a.dup_scalar(lane, V1, V2, i));
            t.case(&format!("ins.from.{l}"), format!("ins v1.{l}[{i}], {}", zr_name(size, 2)), |a| {
                a.ins_from(lane, V1, i, X2)
            });
            for from in 0..count {
                let text = format!("ins v1.{l}[{i}], v2.{l}[{from}]");
                t.case(&format!("ins.{l}"), text, |a| a.ins(lane, V1, i, V2, from));
            }
            t.case(&format!("umov.{l}"), format!("umov {}, v2.{l}[{i}]", zr_name(size, 1)), |a| {
                a.umov(lane, X1, V2, i)
            });
            for into in [Size::W, Size::X] {
                let text = format!("smov {}, v2.{l}[{i}]", zr_name(into, 1));
                t.either(&format!("smov.{into:?}.{l}"), text, |a| a.smov(into, lane, X1, V2, i));
            }
        }
        t.refuse(format!("mov {l}1, v2.{l}[{count}]"), |a| a.dup_scalar(lane, V1, V2, count));
        t.refuse(format!("ins v1.{l}[{count}], {}", zr_name(size, 2)), |a| a.ins_from(lane, V1, count, X2));
        t.refuse(format!("ins v1.{l}[0], v2.{l}[{count}]"), |a| a.ins(lane, V1, 0, V2, count));
        t.refuse(format!("ins v1.{l}[{count}], v2.{l}[0]"), |a| a.ins(lane, V1, count, V2, 0));
        t.refuse(format!("umov {}, v2.{l}[{count}]", zr_name(size, 1)), |a| a.umov(lane, X1, V2, count));
        for [d, n] in sweep::<2>() {
            let (vd, vn) = (d % 32, n % 32);
            t.case(&format!("mov.scalar.{l}"), format!("mov {l}{vd}, v{vn}.{l}[1]"), |a| {
                a.dup_scalar(lane, v(vd), v(vn), 1)
            });
            t.case(
                &format!("ins.from.{l}"),
                format!("ins v{vd}.{l}[1], {}", zr_name(size, n)),
                |a| zr!(n, n => a.ins_from(lane, v(vd), 1, n)),
            );
            t.case(&format!("ins.{l}"), format!("ins v{vd}.{l}[1], v{vn}.{l}[0]"), |a| a.ins(lane, v(vd), 1, v(vn), 0));
            t.case(
                &format!("umov.{l}"),
                format!("umov {}, v{vn}.{l}[1]", zr_name(size, d)),
                |a| zr!(d, d => a.umov(lane, d, v(vn), 1)),
            );
            if lane != Lane::D {
                t.case(
                    &format!("smov.{l}"),
                    format!("smov {}, v{vn}.{l}[1]", zr_name(Size::X, d)),
                    |a| zr!(d, d => a.smov(Size::X, lane, d, v(vn), 1)),
                );
            }
        }
    }
    t.finish();
}
