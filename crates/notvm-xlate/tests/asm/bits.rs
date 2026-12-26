//! Bit fields.

use notvm_xlate::arm64::asm::*;

use crate::*;

#[test]
fn bit_fields() {
    let mut t = Table::new("bits");
    for size in [Size::W, Size::X] {
        let bits = size.bits();
        let w = |r| zr_name(size, r);
        for &op in Bfm::ALL {
            let form = format!("{}.{size:?}", lower(op));
            let write = |a: &mut Asm, d: u8, n: u8, r, s| zr!(d, d => zr!(n, n => a.bfm(op, size, d, n, r, s)));
            let text = |d, n, r: u32, s: u32| format!("{} {}, {}, #{r}, #{s}", lower(op), w(d), w(n));
            for [d, n] in sweep() {
                t.case(&form, text(d, n, 3, 9), |a| write(a, d, n, 3, 9));
            }
            for r in 0..bits {
                for s in 0..bits {
                    t.case(&form, text(1, 2, r, s), |a| write(a, 1, 2, r, s));
                }
            }
            t.refuse(text(1, 2, bits, 0), |a| write(a, 1, 2, bits, 0));
            t.refuse(text(1, 2, 0, bits), |a| write(a, 1, 2, 0, bits));
        }
        for &op in Field::ALL {
            let form = format!("{}.{size:?}", lower(op));
            let write =
                |a: &mut Asm, d: u8, n: u8, lsb, width| zr!(d, d => zr!(n, n => a.field(op, size, d, n, lsb, width)));
            let text = |d, n, lsb: u32, width: u32| format!("{} {}, {}, #{lsb}, #{width}", lower(op), w(d), w(n));
            for [d, n] in sweep() {
                t.case(&form, text(d, n, 3, 9), |a| write(a, d, n, 3, 9));
            }
            for lsb in 0..bits {
                for width in 1..=bits - lsb {
                    t.case(&form, text(1, 2, lsb, width), |a| write(a, 1, 2, lsb, width));
                }
                t.refuse(text(1, 2, lsb, bits - lsb + 1), |a| write(a, 1, 2, lsb, bits - lsb + 1));
                t.refuse(text(1, 2, lsb, 0), |a| write(a, 1, 2, lsb, 0));
            }
            t.refuse(text(1, 2, bits, 1), |a| write(a, 1, 2, bits, 1));
        }
        for &op in ShiftImm::ALL {
            let form = format!("{}.{size:?}", lower(op));
            let write = |a: &mut Asm, d: u8, n: u8, by| zr!(d, d => zr!(n, n => a.shift_imm(op, size, d, n, by)));
            let text = |d, n, by: u32| format!("{} {}, {}, #{by}", lower(op), w(d), w(n));
            for [d, n] in sweep() {
                t.case(&form, text(d, n, 3), |a| write(a, d, n, 3));
            }
            for by in 0..bits {
                t.case(&form, text(1, 2, by), |a| write(a, 1, 2, by));
            }
            t.refuse(text(1, 2, bits), |a| write(a, 1, 2, bits));
        }
        let form = format!("extr.{size:?}");
        let write =
            |a: &mut Asm, [d, n, m]: [u8; 3], lsb| zr!(d, d => zr!(n, n => zr!(m, m => a.extr(size, d, n, m, lsb))));
        let text = |[d, n, m]: [u8; 3], lsb: u32| format!("extr {}, {}, {}, #{lsb}", w(d), w(n), w(m));
        for r in sweep() {
            t.case(&form, text(r, 7), |a| write(a, r, 7));
        }
        for lsb in 0..bits {
            t.case(&form, text([1, 2, 3], lsb), |a| write(a, [1, 2, 3], lsb));
        }
        t.refuse(text([1, 2, 3], bits), |a| write(a, [1, 2, 3], bits));
        for &op in Widen::ALL {
            for [d, n] in sweep::<2>() {
                let source = zr_name(Size::W, n);
                let text = format!("{} {}, {source}", lower(op), w(d));
                t.either(
                    &format!("{}.{size:?}", lower(op)),
                    text,
                    |a| zr!(d, d => zr!(n, n => a.widen(op, size, d, n))),
                );
            }
        }
    }
    t.finish();
}
