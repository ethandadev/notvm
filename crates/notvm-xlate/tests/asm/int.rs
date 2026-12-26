//! Integer arithmetic and logic.

use notvm_xlate::arm64::asm::*;

use crate::*;

const SIZES: [Size; 2] = [Size::W, Size::X];

#[test]
fn add_sub_immediate() {
    let mut t = Table::new("add_sub_imm");
    for size in SIZES {
        for op in AddSub::ALL.iter().copied() {
            let name = lower(op);
            let flags = matches!(op, AddSub::Adds | AddSub::Subs);
            let write = |a: &mut Asm, d: u8, n: u8, value: u32| match op {
                AddSub::Add => sp!(d, d => sp!(n, n => a.add_imm(size, d, n, value))),
                AddSub::Sub => sp!(d, d => sp!(n, n => a.sub_imm(size, d, n, value))),
                AddSub::Adds => zr!(d, d => sp!(n, n => a.adds_imm(size, d, n, value))),
                AddSub::Subs => zr!(d, d => sp!(n, n => a.subs_imm(size, d, n, value))),
            };
            let text = |d: u8, n: u8, value: u32| {
                let d = if flags { zr_name(size, d) } else { sp_name(size, d) };
                format!("{name} {d}, {}, #{value}", sp_name(size, n))
            };
            let form = format!("{name}.imm.{size:?}");
            for [d, n] in sweep() {
                t.case(&form, text(d, n, 17), |a| write(a, d, n, 17));
            }
            for value in [0, 1, 0xfff, 0x1000, 0x2000, 0x7ff000, 0xfff000] {
                t.case(&form, text(1, 2, value), |a| write(a, 1, 2, value));
            }
            for value in [0x1001, 0x100_0000, 0x1fff_f000, u32::MAX] {
                t.refuse(text(1, 2, value), |a| write(a, 1, 2, value));
            }
        }
    }
    t.finish();
}

fn shift_name(shift: Shift, by: u32) -> String {
    format!("{} #{by}", lower(shift))
}

#[test]
fn shifted_registers() {
    let mut t = Table::new("shifted");
    for size in SIZES {
        let bits = size.bits();
        let amounts = [0, 1, bits / 2, bits - 1];
        let arithmetic = AddSub::ALL.iter().map(|&op| (lower(op), Ok(op)));
        let logical = Logic::ALL.iter().map(|&op| (lower(op), Err(op)));
        for (name, op) in arithmetic.chain(logical) {
            let write = |a: &mut Asm, [d, n, m]: [u8; 3], shift, by| {
                zr!(d, d => zr!(n, n => zr!(m, m => match op {
                    Ok(op) => a.add_sub(op, size, d, n, m, shift, by),
                    Err(op) => a.logic(op, size, d, n, m, shift, by),
                })))
            };
            let text = |[d, n, m]: [u8; 3], shift, by| {
                let [d, n, m] = [d, n, m].map(|r| zr_name(size, r));
                format!("{name} {d}, {n}, {m}, {}", shift_name(shift, by))
            };
            let form = format!("{name}.shifted.{size:?}");
            for r in sweep() {
                t.case(&form, text(r, Shift::Lsl, 3), |a| write(a, r, Shift::Lsl, 3));
            }
            for &shift in Shift::ALL {
                for by in amounts {
                    if op.is_ok() && shift == Shift::Ror {
                        t.refuse(text([1, 2, 3], shift, by), |a| write(a, [1, 2, 3], shift, by));
                    } else {
                        t.case(&form, text([1, 2, 3], shift, by), |a| write(a, [1, 2, 3], shift, by));
                    }
                }
                t.refuse(text([1, 2, 3], shift, bits), |a| write(a, [1, 2, 3], shift, bits));
            }
        }
    }
    t.finish();
}

#[test]
fn extended_registers() {
    let mut t = Table::new("extended");
    for size in SIZES {
        for &op in AddSub::ALL {
            let name = lower(op);
            let flags = matches!(op, AddSub::Adds | AddSub::Subs);
            let write = |a: &mut Asm, [d, n, m]: [u8; 3], extend, by| {
                zr!(m, m => sp!(n, n => match op {
                    AddSub::Add => sp!(d, d => a.add_ext(size, d, n, m, extend, by)),
                    AddSub::Sub => sp!(d, d => a.sub_ext(size, d, n, m, extend, by)),
                    AddSub::Adds => zr!(d, d => a.adds_ext(size, d, n, m, extend, by)),
                    AddSub::Subs => zr!(d, d => a.subs_ext(size, d, n, m, extend, by)),
                }))
            };
            let text = |[d, n, m]: [u8; 3], extend: Extend, by: u32| {
                let d = if flags { zr_name(size, d) } else { sp_name(size, d) };
                // The second register is an X register only when all 64 of its bits are taken.
                let wide = size == Size::X && matches!(extend, Extend::Uxtx | Extend::Sxtx);
                let m = zr_name(if wide { Size::X } else { Size::W }, m);
                format!("{name} {d}, {}, {m}, {} #{by}", sp_name(size, n), lower(extend))
            };
            let form = format!("{name}.extended.{size:?}");
            for &extend in Extend::ALL {
                for by in 0..=4 {
                    t.case(&form, text([1, 2, 3], extend, by), |a| write(a, [1, 2, 3], extend, by));
                }
                t.refuse(text([1, 2, 3], extend, 5), |a| write(a, [1, 2, 3], extend, 5));
                for r in sweep() {
                    t.case(&form, text(r, extend, 2), |a| write(a, r, extend, 2));
                }
            }
        }
    }
    t.finish();
}

#[test]
fn logical_immediates() {
    let mut t = Table::new("logical_imm");
    for size in SIZES {
        // Every value a logical immediate can have.
        let mut values = std::collections::BTreeSet::new();
        for element in [2u32, 4, 8, 16, 32, 64] {
            for ones in 1..element {
                for rotate in 0..element {
                    let one: u128 = (1 << ones) - 1;
                    let turned = (one >> rotate | one << (element - rotate)) & ((1 << element) - 1);
                    let mut value = 0;
                    for at in (0..64).step_by(element as usize) {
                        value |= (turned as u64) << at;
                    }
                    if element <= size.bits() {
                        values.insert(if size == Size::W { u64::from(value as u32) } else { value });
                    }
                }
            }
        }
        assert_eq!(values.len(), if size == Size::W { 1302 } else { 5334 });
        for (name, op) in [("and", 0), ("orr", 1), ("eor", 2), ("ands", 3)] {
            let write = |a: &mut Asm, d: u8, n: u8, value: u64| {
                zr!(n, n => match op {
                    0 => sp!(d, d => a.and_imm(size, d, n, value)),
                    1 => sp!(d, d => a.orr_imm(size, d, n, value)),
                    2 => sp!(d, d => a.eor_imm(size, d, n, value)),
                    _ => zr!(d, d => a.ands_imm(size, d, n, value)),
                })
            };
            let text = |d: u8, n: u8, value: u64| {
                let d = if op == 3 { zr_name(size, d) } else { sp_name(size, d) };
                format!("{name} {d}, {}, #{value:#x}", zr_name(size, n))
            };
            let form = format!("{name}.imm.{size:?}");
            for [d, n] in sweep() {
                t.case(&form, text(d, n, 0xff), |a| write(a, d, n, 0xff));
            }
            for &value in &values {
                t.case(&form, text(1, 2, value), |a| write(a, 1, 2, value));
            }
        }
        // Nothing else is taken: the neighbours of every value, and 100,000 others.
        let mut random = 0x9e37_79b9_7f4a_7c15u64;
        let near = values.iter().flat_map(|&v| [v.wrapping_add(1), v.wrapping_sub(1), v ^ 0x20]);
        let others = near.chain(std::iter::repeat_with(|| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random
        }));
        for value in others.take(values.len() * 3 + 100_000) {
            let value = if size == Size::W { u64::from(value as u32) } else { value };
            assert_eq!(bitmask(size, value).is_some(), values.contains(&value), "{value:#x} {size:?}");
        }
        let top = if size == Size::W { u64::from(u32::MAX) } else { u64::MAX };
        for value in [0, top, 5, 0x1234] {
            t.refuse(format!("and {}, {}, #{value:#x}", zr_name(size, 1), zr_name(size, 2)), |a| {
                a.and_imm(size, X1, X2, value)
            });
        }
    }
    assert_eq!(bitmask(Size::W, 0x1_0000_0001), None);
    t.finish();
}

#[test]
fn data_processing() {
    let mut t = Table::new("data");
    for size in SIZES {
        let w = |r| zr_name(size, r);
        for &op in Carry::ALL {
            for r in sweep::<3>() {
                let [d, n, m] = r;
                let text = format!("{} {}, {}, {}", lower(op), w(d), w(n), w(m));
                t.case(&format!("{}.{size:?}", lower(op)), text, |a| {
                    zr!(d, d => zr!(n, n => zr!(m, m => a.carry(op, size, d, n, m))));
                    Ok(())
                });
            }
        }
        for &op in Dp2::ALL {
            for [d, n, m] in sweep::<3>() {
                let text = format!("{} {}, {}, {}", lower(op), w(d), w(n), w(m));
                t.case(&format!("{}.{size:?}", lower(op)), text, |a| {
                    zr!(d, d => zr!(n, n => zr!(m, m => a.dp2(op, size, d, n, m))));
                    Ok(())
                });
            }
        }
        for &op in Dp1::ALL {
            for [d, n] in sweep::<2>() {
                let text = format!("{} {}, {}", lower(op), w(d), w(n));
                t.either(&format!("{}.{size:?}", lower(op)), text, |a| zr!(d, d => zr!(n, n => a.dp1(op, size, d, n))));
            }
        }
        for [d, n, m, x] in sweep::<4>() {
            for (name, subtract) in [("madd", false), ("msub", true)] {
                let text = format!("{name} {}, {}, {}, {}", w(d), w(n), w(m), w(x));
                t.case(&format!("{name}.{size:?}"), text, |a| {
                    zr!(d, d => zr!(n, n => zr!(m, m => zr!(x, x => if subtract {
                        a.msub(size, d, n, m, x)
                    } else {
                        a.madd(size, d, n, m, x)
                    }))));
                    Ok(())
                });
            }
        }
        for [d, m] in sweep::<2>() {
            t.case(&format!("mov.{size:?}"), format!("mov {}, {}", w(d), w(m)), |a| {
                zr!(d, d => zr!(m, m => a.mov(size, d, m)));
                Ok(())
            });
            let text = format!("mov {}, {}", sp_name(size, d), sp_name(size, m));
            // Without the stack pointer on either side clang writes the other MOV.
            if d == 31 || m == 31 {
                t.case(&format!("mov_sp.{size:?}"), text, |a| {
                    sp!(d, d => sp!(m, m => a.mov_sp(size, d, m)));
                    Ok(())
                });
            }
        }
    }
    for &op in Long::ALL {
        for [d, n, m, x] in sweep::<4>() {
            let text = format!(
                "{} {}, {}, {}, {}",
                lower(op),
                zr_name(Size::X, d),
                zr_name(Size::W, n),
                zr_name(Size::W, m),
                zr_name(Size::X, x)
            );
            t.case(&lower(op), text, |a| {
                zr!(d, d => zr!(n, n => zr!(m, m => zr!(x, x => a.long(op, d, n, m, x)))));
                Ok(())
            });
        }
    }
    for [d, n, m] in sweep::<3>() {
        for (name, unsigned) in [("smulh", false), ("umulh", true)] {
            let [x, y, z] = [d, n, m].map(|r| zr_name(Size::X, r));
            t.case(name, format!("{name} {x}, {y}, {z}"), |a| {
                zr!(d, d => zr!(n, n => zr!(m, m => if unsigned { a.umulh(d, n, m) } else { a.smulh(d, n, m) })));
                Ok(())
            });
        }
        for &op in Crc::ALL {
            let wide = if lower(op).ends_with('x') { Size::X } else { Size::W };
            let text = format!("{} {}, {}, {}", lower(op), zr_name(Size::W, d), zr_name(Size::W, n), zr_name(wide, m));
            t.case(&lower(op), text, |a| {
                zr!(d, d => zr!(n, n => zr!(m, m => a.crc(op, d, n, m))));
                Ok(())
            });
        }
    }
    t.finish();
}

#[test]
fn selects_and_compares() {
    let mut t = Table::new("select");
    for size in SIZES {
        let w = |r| zr_name(size, r);
        for &cond in Cond::ALL {
            let c = lower(cond);
            for &op in Select::ALL {
                let text = format!("{} {}, {}, {}, {c}", lower(op), w(1), w(2), w(3));
                t.case(&format!("{}.{size:?}", lower(op)), text, |a| {
                    a.select(op, size, X1, X2, X3, cond);
                    Ok(())
                });
            }
            for (name, mask) in [("cset", false), ("csetm", true)] {
                let text = format!("{name} {}, {c}", w(1));
                let write = |a: &mut Asm| if mask { a.csetm(size, X1, cond) } else { a.cset(size, X1, cond) };
                if cond.invert().is_some() {
                    t.case(&format!("{name}.{size:?}"), text, write);
                } else {
                    t.refuse(text, write);
                }
            }
        }
        for &op in Select::ALL {
            for [d, n, m] in sweep::<3>() {
                let text = format!("{} {}, {}, {}, ne", lower(op), w(d), w(n), w(m));
                t.case(&format!("{}.{size:?}", lower(op)), text, |a| {
                    zr!(d, d => zr!(n, n => zr!(m, m => a.select(op, size, d, n, m, Cond::Ne))));
                    Ok(())
                });
            }
        }
        for (name, negative) in [("ccmp", false), ("ccmn", true)] {
            let registers = |a: &mut Asm, n: u8, m: u8, nzcv, cond| {
                zr!(n, n => zr!(m, m => if negative {
                    a.ccmn(size, n, m, nzcv, cond)
                } else {
                    a.ccmp(size, n, m, nzcv, cond)
                }))
            };
            let number = |a: &mut Asm, n: u8, value, nzcv, cond| {
                zr!(n, n => if negative {
                    a.ccmn_imm(size, n, value, nzcv, cond)
                } else {
                    a.ccmp_imm(size, n, value, nzcv, cond)
                })
            };
            for [n, m] in sweep::<2>() {
                let text = format!("{name} {}, {}, #5, lt", w(n), w(m));
                t.case(&format!("{name}.{size:?}"), text, |a| registers(a, n, m, 5, Cond::Lt));
                let text = format!("{name} {}, #{m}, #5, lt", w(n));
                t.case(&format!("{name}.imm.{size:?}"), text, |a| number(a, n, u32::from(m), 5, Cond::Lt));
            }
            for &cond in Cond::ALL {
                for nzcv in 0..16 {
                    let text = format!("{name} {}, {}, #{nzcv}, {}", w(1), w(2), lower(cond));
                    t.case(&format!("{name}.{size:?}"), text, |a| registers(a, 1, 2, nzcv, cond));
                    let text = format!("{name} {}, #31, #{nzcv}, {}", w(1), lower(cond));
                    t.case(&format!("{name}.imm.{size:?}"), text, |a| number(a, 1, 31, nzcv, cond));
                }
            }
            t.refuse(format!("{name} {}, {}, #16, eq", w(1), w(2)), |a| registers(a, 1, 2, 16, Cond::Eq));
            t.refuse(format!("{name} {}, #32, #0, eq", w(1)), |a| number(a, 1, 32, 0, Cond::Eq));
            t.refuse(format!("{name} {}, #0, #16, eq", w(1)), |a| number(a, 1, 0, 16, Cond::Eq));
        }
    }
    t.finish();
}
