//! Loads and stores of two registers.

use notvm_xlate::arm64::asm::*;

use crate::*;

fn pair_text(mnemonic: &str, first: &str, second: &str, mode: usize, n: u8, offset: i64) -> String {
    let n = base(n);
    match mode {
        0 | 3 => format!("{mnemonic} {first}, {second}, [{n}, #{offset}]"),
        1 => format!("{mnemonic} {first}, {second}, [{n}, #{offset}]!"),
        _ => format!("{mnemonic} {first}, {second}, [{n}], #{offset}"),
    }
}

fn pair_addr(mode: usize, n: u8, offset: i64) -> PairAddr {
    let n = base_reg(n);
    [PairAddr::Off, PairAddr::Pre, PairAddr::Post, PairAddr::NonTemporal][mode](n, offset)
}

fn vector_name(width: VWidth, number: u8) -> String {
    format!("{}{number}", lower(width))
}

#[test]
fn pairs() {
    let mut t = Table::new("pair");
    // Name, the size in the table's form, bytes, whether it loads, and our method.
    type Write = fn(&mut Asm, u8, u8, PairAddr) -> Result;
    let general: [(&str, Size, i64, bool, Write); 5] = [
        ("ldp", Size::W, 4, true, |a, d, e, at| zr!(d, d => zr!(e, e => a.ldp(Size::W, d, e, at)))),
        ("ldp", Size::X, 8, true, |a, d, e, at| zr!(d, d => zr!(e, e => a.ldp(Size::X, d, e, at)))),
        ("stp", Size::W, 4, false, |a, d, e, at| zr!(d, d => zr!(e, e => a.stp(Size::W, d, e, at)))),
        ("stp", Size::X, 8, false, |a, d, e, at| zr!(d, d => zr!(e, e => a.stp(Size::X, d, e, at)))),
        ("ldpsw", Size::X, 4, true, |a, d, e, at| zr!(d, d => zr!(e, e => a.ldpsw(d, e, at)))),
    ];
    for (name, size, bytes, load, write) in general {
        for mode in 0..4 {
            let mnemonic = match (mode, name) {
                (3, "ldp") => "ldnp",
                (3, "stp") => "stnp",
                _ => name,
            };
            let form = format!("{mnemonic}.{size:?}.{mode}");
            let text = |d, e, n, offset| pair_text(mnemonic, &zr_name(size, d), &zr_name(size, e), mode, n, offset);
            if mode == 3 && name == "ldpsw" {
                t.refuse_ours("ldpsw, non-temporal", |a| write(a, 1, 2, pair_addr(3, 3, 0)));
                continue;
            }
            for [d, e, n] in sweep::<3>() {
                let writeback = matches!(mode, 1 | 2) && n != 31;
                if load && d == e || (name == "ldpsw" && writeback && (d == n || e == n)) {
                    // clang only warns of these, though what they do is not defined.
                    t.refuse_ours(&text(d, e, n, bytes), |a| write(a, d, e, pair_addr(mode, n, bytes)));
                } else if writeback && (d == n || e == n) {
                    t.refuse(text(d, e, n, bytes), |a| write(a, d, e, pair_addr(mode, n, bytes)));
                } else {
                    t.case(&form, text(d, e, n, bytes), |a| write(a, d, e, pair_addr(mode, n, bytes)));
                }
            }
            for offset in [-64, -1, 0, 1, 63].map(|i| i * bytes) {
                t.case(&form, text(1, 2, 3, offset), |a| write(a, 1, 2, pair_addr(mode, 3, offset)));
            }
            for offset in [-65 * bytes, 64 * bytes, bytes / 2] {
                t.refuse(text(1, 2, 3, offset), |a| write(a, 1, 2, pair_addr(mode, 3, offset)));
            }
        }
    }
    for &width in VWidth::ALL {
        for load in [false, true] {
            for mode in 0..4 {
                let mnemonic = [["stp", "stp", "stp", "stnp"], ["ldp", "ldp", "ldp", "ldnp"]][usize::from(load)][mode];
                let write = |a: &mut Asm, d: u8, e: u8, at| {
                    if load {
                        a.ldp_v(width, v(d), v(e), at)
                    } else {
                        a.stp_v(width, v(d), v(e), at)
                    }
                };
                let text = |d, e, n, offset| {
                    pair_text(mnemonic, &vector_name(width, d), &vector_name(width, e), mode, n, offset)
                };
                if matches!(width, VWidth::B | VWidth::H) {
                    t.refuse(text(1, 2, 3, 0), |a| write(a, 1, 2, pair_addr(mode, 3, 0)));
                    continue;
                }
                let bytes = 1i64 << width as u32;
                let form = format!("{mnemonic}.{width:?}.{mode}");
                for [d, e, n] in sweep::<3>() {
                    if load && d == e {
                        t.refuse_ours(&text(d, e, n, bytes), |a| write(a, d, e, pair_addr(mode, n, bytes)));
                    } else {
                        t.case(&form, text(d, e, n, bytes), |a| write(a, d, e, pair_addr(mode, n, bytes)));
                    }
                }
                for offset in [-64, -1, 0, 63].map(|i| i * bytes) {
                    t.case(&form, text(1, 2, 3, offset), |a| write(a, 1, 2, pair_addr(mode, 3, offset)));
                }
                for offset in [-65 * bytes, 64 * bytes, 2] {
                    t.refuse(text(1, 2, 3, offset), |a| write(a, 1, 2, pair_addr(mode, 3, offset)));
                }
            }
        }
    }
    t.finish();
}
