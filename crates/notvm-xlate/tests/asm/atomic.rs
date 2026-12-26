//! Ordered, exclusive and atomic accesses.

use notvm_xlate::arm64::asm::*;

use crate::*;

fn size_of(width: Width) -> Size {
    if width == Width::X {
        Size::X
    } else {
        Size::W
    }
}

fn suffix(width: Width) -> &'static str {
    ["b", "h", "", ""][width as usize]
}

fn order_name(order: Order) -> &'static str {
    match order {
        Order::Plain => "",
        Order::A => "a",
        Order::L => "l",
        Order::Al => "al",
    }
}

#[test]
fn ordered() {
    let mut t = Table::new("ordered");
    for [d, n] in sweep::<2>() {
        for &width in Width::ALL {
            let (data, s) = (zr_name(size_of(width), d), suffix(width));
            let at = base(n);
            for name in ["ldar", "stlr", "ldapr", "ldxr", "ldaxr"] {
                t.case(&format!("{name}.{width:?}"), format!("{name}{s} {data}, [{at}]"), |a| {
                    zr!(d, d => match name {
                        "ldar" => a.ldar(width, d, base_reg(n)),
                        "stlr" => a.stlr(width, d, base_reg(n)),
                        "ldapr" => a.ldapr(width, d, base_reg(n)),
                        "ldxr" => a.ldxr(width, false, d, base_reg(n)),
                        _ => a.ldxr(width, true, d, base_reg(n)),
                    });
                    Ok(())
                });
            }
            let text = format!("ldapur{s} {data}, [{at}, #-5]");
            t.case("ldapur", text, |a| zr!(d, d => a.ldapur(width, d, base_reg(n), -5)));
            let text = format!("stlur{s} {data}, [{at}, #200]");
            t.case("stlur", text, |a| zr!(d, d => a.stlur(width, d, base_reg(n), 200)));
        }
        for &how in Signed::ALL {
            let (size, s) = match how {
                Signed::BToW => (Size::W, "b"),
                Signed::BToX => (Size::X, "b"),
                Signed::HToW => (Size::W, "h"),
                Signed::HToX => (Size::X, "h"),
                Signed::WToX => (Size::X, "w"),
            };
            let text = format!("ldapurs{s} {}, [{}, #7]", zr_name(size, d), base(n));
            t.case("ldapurs", text, |a| zr!(d, d => a.ldapurs(how, d, base_reg(n), 7)));
        }
    }
    for offset in [-256, -1, 0, 1, 255] {
        t.case("ldapur", format!("ldapur x1, [x2, #{offset}]"), |a| a.ldapur(Width::X, X1, X2, offset));
        t.case("stlur", format!("stlur x1, [x2, #{offset}]"), |a| a.stlur(Width::X, X1, X2, offset));
    }
    for offset in [-257, 256] {
        t.refuse(format!("ldapur x1, [x2, #{offset}]"), |a| a.ldapur(Width::X, X1, X2, offset));
        t.refuse(format!("stlur x1, [x2, #{offset}]"), |a| a.stlur(Width::X, X1, X2, offset));
    }
    t.finish();
}

#[test]
fn exclusive_stores_and_pairs() {
    let mut t = Table::new("exclusive");
    for &width in Width::ALL {
        for (name, release) in [("stxr", false), ("stlxr", true)] {
            for [s, d, n] in sweep::<3>() {
                let text = format!(
                    "{name}{} {}, {}, [{}]",
                    suffix(width),
                    zr_name(Size::W, s),
                    zr_name(size_of(width), d),
                    base(n)
                );
                let write = |a: &mut Asm| zr!(s, s => zr!(d, d => a.stxr(width, release, s, d, base_reg(n))));
                if s == d || (s == n && s != 31) {
                    // Constrained unpredictable: clang takes some of these, we take none.
                    t.refuse_ours(&text, write);
                } else {
                    t.case(&format!("{name}.{width:?}"), text, write);
                }
            }
        }
    }
    for size in [Size::W, Size::X] {
        for (name, acquire) in [("ldxp", false), ("ldaxp", true)] {
            for [d, e, n] in sweep::<3>() {
                let text = format!("{name} {}, {}, [{}]", zr_name(size, d), zr_name(size, e), base(n));
                let write = |a: &mut Asm| zr!(d, d => zr!(e, e => a.ldxp(size, acquire, d, e, base_reg(n))));
                if d == e {
                    // clang only warns: the architecture does not say what such a load does.
                    t.refuse_ours(&text, write);
                } else {
                    t.case(&format!("{name}.{size:?}"), text, write);
                }
            }
        }
        for (name, release) in [("stxp", false), ("stlxp", true)] {
            for [s, d, e, n] in sweep::<4>() {
                let text = format!(
                    "{name} {}, {}, {}, [{}]",
                    zr_name(Size::W, s),
                    zr_name(size, d),
                    zr_name(size, e),
                    base(n)
                );
                let write =
                    |a: &mut Asm| zr!(s, s => zr!(d, d => zr!(e, e => a.stxp(size, release, s, d, e, base_reg(n)))));
                if s == d || s == e || (s == n && s != 31) {
                    t.refuse_ours(&text, write);
                } else {
                    t.case(&format!("{name}.{size:?}"), text, write);
                }
            }
        }
    }
    t.finish();
}

#[test]
fn atomics() {
    let mut t = Table::new("lse");
    for &width in Width::ALL {
        for &order in Order::ALL {
            let (size, o, s) = (size_of(width), order_name(order), suffix(width));
            for [x, y, n] in sweep::<3>() {
                let (first, second, at) = (zr_name(size, x), zr_name(size, y), base(n));
                t.case(&format!("cas{o}.{width:?}"), format!("cas{o}{s} {first}, {second}, [{at}]"), |a| {
                    zr!(x, x => zr!(y, y => a.cas(width, order, x, y, base_reg(n))));
                    Ok(())
                });
                for &op in Atomic::ALL {
                    let name = format!("{}{o}{s}", lower(op));
                    t.case(&format!("{name}.{width:?}"), format!("{name} {first}, {second}, [{at}]"), |a| {
                        zr!(x, x => zr!(y, y => a.atomic(op, width, order, x, y, base_reg(n))));
                        Ok(())
                    });
                }
            }
        }
    }
    for size in [Size::W, Size::X] {
        for &order in Order::ALL {
            let name = format!("casp{}", order_name(order));
            let mut all: Vec<[u8; 3]> = Vec::new();
            for number in 0..31 {
                all.extend([[number, 4, 2], [4, number, 2]]);
            }
            all.extend((0..32).map(|n| [0, 2, n]));
            for [s, d, n] in all {
                let r = |r| zr_name(size, r);
                let text = format!("{name} {}, {}, {}, {}, [{}]", r(s), r(s + 1), r(d), r((d + 1).min(31)), base(n));
                let write = |a: &mut Asm| a.casp(size, order, gp(s).unwrap(), gp(d).unwrap(), base_reg(n));
                if s % 2 == 0 && d % 2 == 0 {
                    t.case(&format!("{name}.{size:?}"), text, write);
                } else {
                    t.refuse(text, write);
                }
            }
        }
    }
    t.finish();
}
