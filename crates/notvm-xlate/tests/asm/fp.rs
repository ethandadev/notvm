//! Scalar floating point.

use notvm_xlate::arm64::asm::*;

use crate::*;

fn name(size: Precision, number: u8) -> String {
    format!("{}{number}", lower(size))
}

/// The numbers of the vector registers: every one fits in five bits.
fn vectors<const N: usize>() -> Vec<[u8; N]> {
    sweep()
}

#[test]
fn arithmetic() {
    let mut t = Table::new("fp");
    for &size in Precision::ALL {
        let r = |n| name(size, n);
        for &op in Fp1::ALL {
            for [d, n] in vectors::<2>() {
                let text = format!("{} {}, {}", lower(op), r(d), r(n));
                t.either(&format!("{}.{size:?}", lower(op)), text, |a| a.fp1(op, size, v(d), v(n)));
            }
        }
        for &op in Fp2::ALL {
            for [d, n, m] in vectors::<3>() {
                let text = format!("{} {}, {}, {}", lower(op), r(d), r(n), r(m));
                t.case(&format!("{}.{size:?}", lower(op)), text, |a| {
                    a.fp2(op, size, v(d), v(n), v(m));
                    Ok(())
                });
            }
        }
        for &op in Fp3::ALL {
            for [d, n, m, x] in vectors::<4>() {
                let text = format!("{} {}, {}, {}, {}", lower(op), r(d), r(n), r(m), r(x));
                t.case(&format!("{}.{size:?}", lower(op)), text, |a| {
                    a.fp3(op, size, v(d), v(n), v(m), v(x));
                    Ok(())
                });
            }
        }
        for &to in Precision::ALL {
            for [d, n] in vectors::<2>() {
                let text = format!("fcvt {}, {}", name(to, d), r(n));
                let write = |a: &mut Asm| a.fcvt(to, size, v(d), v(n));
                if to == size {
                    t.refuse(text, write);
                } else {
                    t.case(&format!("fcvt.{to:?}.{size:?}"), text, write);
                }
            }
        }
        for (mnemonic, signaling) in [("fcmp", false), ("fcmpe", true)] {
            for [n, m] in vectors::<2>() {
                let text = format!("{mnemonic} {}, {}", r(n), r(m));
                t.case(&format!("{mnemonic}.{size:?}"), text, |a| {
                    a.fcmp(size, signaling, v(n), v(m));
                    Ok(())
                });
                t.case(&format!("{mnemonic}.zero.{size:?}"), format!("{mnemonic} {}, #0.0", r(n)), |a| {
                    a.fcmp_zero(size, signaling, v(n));
                    Ok(())
                });
            }
        }
        for (mnemonic, signaling) in [("fccmp", false), ("fccmpe", true)] {
            let form = format!("{mnemonic}.{size:?}");
            for [n, m] in vectors::<2>() {
                let text = format!("{mnemonic} {}, {}, #3, ge", r(n), r(m));
                t.case(&form, text, |a| a.fccmp(size, signaling, v(n), v(m), 3, Cond::Ge));
            }
            for &cond in Cond::ALL {
                for nzcv in 0..16 {
                    let text = format!("{mnemonic} {}, {}, #{nzcv}, {}", r(1), r(2), lower(cond));
                    t.case(&form, text, |a| a.fccmp(size, signaling, V1, V2, nzcv, cond));
                }
            }
            let text = format!("{mnemonic} {}, {}, #16, eq", r(1), r(2));
            t.refuse(text, |a| a.fccmp(size, signaling, V1, V2, 16, Cond::Eq));
        }
        let form = format!("fcsel.{size:?}");
        let mut every: Vec<([u8; 3], Cond)> = vectors::<3>().into_iter().map(|r| (r, Cond::Hi)).collect();
        every.extend(Cond::ALL.iter().map(|&c| ([1, 2, 3], c)));
        for ([d, n, m], cond) in every {
            let text = format!("fcsel {}, {}, {}, {}", r(d), r(n), r(m), lower(cond));
            t.case(&form, text, |a| {
                a.fcsel(size, v(d), v(n), v(m), cond);
                Ok(())
            });
        }
        // Every number the 8 bits can say, and some they cannot.
        for high in [false, true] {
            for exponent in -3..=4 {
                for part in 16..32 {
                    let value = f64::from(part) / 16.0 * 2f64.powi(exponent) * if high { -1.0 } else { 1.0 };
                    let text = format!("fmov {}, #{value:.7}", r(1));
                    t.case(&format!("fmov.imm.{size:?}"), text, |a| a.fmov_imm(size, V1, value));
                }
            }
        }
        for d in 0..32 {
            t.case(&format!("fmov.imm.{size:?}"), format!("fmov {}, #1.5", r(d)), |a| a.fmov_imm(size, v(d), 1.5));
        }
        for value in [0.0, -0.0, 0.0625, 32.0, 1.03125, 0.1, f64::INFINITY, f64::NAN, 1.0 + f64::EPSILON] {
            t.refuse_ours(&format!("fmov {value}"), |a| a.fmov_imm(size, V1, value));
        }
    }
    let mut taken = 0;
    for top in 0..=u16::MAX {
        taken += u32::from(fp_imm(f64::from_bits(u64::from(top) << 48)).is_some());
    }
    assert_eq!(taken, 256);
    t.finish();
}

#[test]
fn conversions() {
    let mut t = Table::new("fp_int");
    for &size in Precision::ALL {
        for gp_size in [Size::W, Size::X] {
            let bits = gp_size.bits();
            let form = |op: String| format!("{op}.{gp_size:?}.{size:?}");
            for [d, n] in sweep::<2>() {
                for &op in ToInt::ALL {
                    let text = format!("{} {}, {}", lower(op), zr_name(gp_size, d), name(size, n));
                    t.case(&form(lower(op)), text, |a| {
                        zr!(d, d => a.to_int(op, gp_size, size, d, v(n)));
                        Ok(())
                    });
                }
                for &op in FromInt::ALL {
                    let text = format!("{} {}, {}", lower(op), name(size, d), zr_name(gp_size, n));
                    t.case(&form(lower(op)), text.clone(), |a| {
                        zr!(n, n => a.from_int(op, gp_size, size, v(d), n));
                        Ok(())
                    });
                    let text = format!("{}, #5", text);
                    t.case(
                        &form(format!("{}.fixed", lower(op))),
                        text,
                        |a| zr!(n, n => a.from_fixed(op, gp_size, size, v(d), n, 5)),
                    );
                }
                for op in [ToInt::Fcvtzs, ToInt::Fcvtzu] {
                    let text = format!("{} {}, {}, #5", lower(op), zr_name(gp_size, d), name(size, n));
                    t.case(
                        &form(format!("{}.fixed", lower(op))),
                        text,
                        |a| zr!(d, d => a.to_fixed(op, gp_size, size, d, v(n), 5)),
                    );
                }
                let to = format!("fmov {}, {}", zr_name(gp_size, d), name(size, n));
                t.either(&form("fmov.to".into()), to, |a| zr!(d, d => a.fmov_to(gp_size, size, d, v(n))));
                let from = format!("fmov {}, {}", name(size, d), zr_name(gp_size, n));
                t.either(&form("fmov.from".into()), from, |a| zr!(n, n => a.fmov_from(gp_size, size, v(d), n)));
            }
            for fbits in 1..=bits {
                let (g, f) = (zr_name(gp_size, 1), name(size, 2));
                t.case(&form("fcvtzs.fixed".into()), format!("fcvtzs {g}, {f}, #{fbits}"), |a| {
                    a.to_fixed(ToInt::Fcvtzs, gp_size, size, X1, V2, fbits)
                });
                t.case(&form("ucvtf.fixed".into()), format!("ucvtf {f}, {g}, #{fbits}"), |a| {
                    a.from_fixed(FromInt::Ucvtf, gp_size, size, V2, X1, fbits)
                });
            }
            for fbits in [0, bits + 1] {
                let text = format!("scvtf {}, {}, #{fbits}", name(size, 1), zr_name(gp_size, 2));
                // clang takes these and encodes another number.
                t.refuse_ours(&text, |a| a.from_fixed(FromInt::Scvtf, gp_size, size, V1, X2, fbits));
                let text = format!("fcvtzu {}, {}, #{fbits}", zr_name(gp_size, 2), name(size, 1));
                t.refuse(text, |a| a.to_fixed(ToInt::Fcvtzu, gp_size, size, X2, V1, fbits));
            }
            t.refuse_ours("fcvtns to fixed point", |a| a.to_fixed(ToInt::Fcvtns, gp_size, size, X2, V1, 4));
        }
    }
    for [d, n] in sweep::<2>() {
        t.case("fmov.from.high", format!("fmov v{}.d[1], {}", d % 32, zr_name(Size::X, n)), |a| {
            zr!(n, n => a.fmov_from_high(v(d), n));
            Ok(())
        });
        t.case("fmov.to.high", format!("fmov {}, v{}.d[1]", zr_name(Size::X, d), n % 32), |a| {
            zr!(d, d => a.fmov_to_high(d, v(n)));
            Ok(())
        });
    }
    t.finish();
}
