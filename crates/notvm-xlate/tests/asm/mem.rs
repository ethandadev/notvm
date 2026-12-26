//! Loads and stores.

use notvm_xlate::arm64::asm::*;

use crate::*;

/// Offsets for a size of `bytes`: both forms' ends, and what lies between and beyond them.
fn offsets(bytes: i64) -> Vec<i64> {
    let mut all = vec![0, 1, 2, 4, 8, 16, 255, -1, -8, -256, bytes, 4095 * bytes, 4094 * bytes, 256 / bytes * bytes];
    all.sort_unstable();
    all.dedup();
    all
}

fn too_far(bytes: i64) -> Vec<i64> {
    let mut all = vec![-257, -512, 4096 * bytes, 4095 * bytes + 1, 100_000, i64::MIN, i64::MAX];
    all.retain(|&o| o > 4095 * bytes || o < -256);
    all
}

fn index_name(how: Index, number: u8) -> String {
    zr_name(if matches!(how, Index::Lsl | Index::Sxtx) { Size::X } else { Size::W }, number)
}

/// `[base, index, ...]` as written; `log` is the size's.
fn indexed(n: u8, m: u8, how: Index, scaled: bool, log: u32) -> String {
    let (n, m) = (base(n), index_name(how, m));
    match (how, scaled) {
        (Index::Lsl, false) => format!("[{n}, {m}]"),
        (Index::Lsl, true) => format!("[{n}, {m}, lsl #{log}]"),
        (_, false) => format!("[{n}, {m}, {}]", lower(how)),
        (_, true) => format!("[{n}, {m}, {} #{log}]", lower(how)),
    }
}

fn index_reg(number: u8) -> IndexReg {
    zr!(number, r => r.into())
}

/// Every address a single load or store can have. `clash` says that the data register numbered `t`
/// may not be a base that is written back.
#[allow(clippy::too_many_arguments)]
fn every_address(
    t: &mut Table,
    form: &str,
    mnemonic: &str,
    register: &dyn Fn(u8) -> String,
    log: u32,
    clash: bool,
    write: &dyn Fn(&mut Asm, u8, Addr) -> Result,
) {
    let bytes = 1i64 << log;
    let unscaled = match mnemonic {
        "prfm" => "prfum".to_string(),
        name => name.replacen("ld", "ldu", 1).replacen("st", "stu", 1),
    };
    let writeback = mnemonic != "prfm";
    for [d, n] in sweep::<2>() {
        let data = register(d);
        let address = base_reg(n);
        let text = format!("{mnemonic} {data}, [{}, #{}]", base(n), bytes);
        t.case(form, text, |a| write(a, d, Addr::Off(address, bytes)));
        let text = format!("{unscaled} {data}, [{}, #-3]", base(n));
        t.case(form, text, |a| write(a, d, Addr::Unscaled(address, -3)));
        if writeback {
            let pre = format!("{mnemonic} {data}, [{}, #-16]!", base(n));
            let post = format!("{mnemonic} {data}, [{}], #16", base(n));
            if clash && d == n && d != 31 {
                t.refuse(pre, |a| write(a, d, Addr::Pre(address, -16)));
                t.refuse(post, |a| write(a, d, Addr::Post(address, 16)));
            } else {
                t.case(form, pre, |a| write(a, d, Addr::Pre(address, -16)));
                t.case(form, post, |a| write(a, d, Addr::Post(address, 16)));
            }
        }
    }
    let data = register(1);
    for offset in offsets(bytes) {
        // Outside the scaled form's reach clang writes the unscaled one by itself, as we do; not for PRFM.
        let text = format!("{mnemonic} {data}, [x2, #{offset}]");
        let scaled = offset >= 0 && offset % bytes == 0 && offset / bytes <= 4095;
        if writeback || scaled {
            t.case(form, text, |a| write(a, 1, Addr::off(X2, offset)));
        } else {
            t.refuse(text, |a| write(a, 1, Addr::off(X2, offset)));
        }
    }
    for offset in too_far(bytes) {
        let text = format!("{mnemonic} {data}, [x2, #{offset}]");
        t.refuse(text, |a| write(a, 1, Addr::off(X2, offset)));
    }
    for offset in [-256, -1, 0, 1, 255] {
        t.case(form, format!("{unscaled} {data}, [x2, #{offset}]"), |a| write(a, 1, Addr::unscaled(X2, offset)));
        if writeback {
            t.case(form, format!("{mnemonic} {data}, [x2, #{offset}]!"), |a| write(a, 1, Addr::pre(X2, offset)));
            t.case(form, format!("{mnemonic} {data}, [x2], #{offset}"), |a| write(a, 1, Addr::post(X2, offset)));
        }
    }
    for offset in [-257, 256] {
        t.refuse(format!("{unscaled} {data}, [x2, #{offset}]"), |a| write(a, 1, Addr::unscaled(X2, offset)));
        if writeback {
            t.refuse(format!("{mnemonic} {data}, [x2, #{offset}]!"), |a| write(a, 1, Addr::pre(X2, offset)));
            t.refuse(format!("{mnemonic} {data}, [x2], #{offset}"), |a| write(a, 1, Addr::post(X2, offset)));
        }
    }
    if !writeback {
        t.refuse_ours("prfm with writeback", |a| write(a, 1, Addr::pre(X2, 8)));
        t.refuse_ours("prfm with writeback", |a| write(a, 1, Addr::post(X2, 8)));
    }
    for &how in Index::ALL {
        for scaled in [false, true] {
            // `[x1, x2, lsl #0]` is how clang is told of the shift bit with a size of one byte.
            for [d, n, m] in sweep::<3>() {
                let text = format!("{mnemonic} {}, {}", register(d), indexed(n, m, how, scaled, log));
                let address = Addr::Reg(base_reg(n), index_reg(m), how, scaled);
                t.case(form, text, |a| write(a, d, address));
            }
        }
    }
}

#[test]
fn integer_loads_and_stores() {
    let mut t = Table::new("mem");
    for &width in Width::ALL {
        let size = if width == Width::X { Size::X } else { Size::W };
        let suffix = ["b", "h", "", ""][width as usize];
        let log = width as u32;
        let register = |r| zr_name(size, r);
        for load in [false, true] {
            let mnemonic = format!("{}r{suffix}", if load { "ld" } else { "st" });
            every_address(
                &mut t,
                &format!("{mnemonic}.{width:?}"),
                &mnemonic,
                &register,
                log,
                true,
                &|a, d, at| zr!(d, d => if load { a.ldr(width, d, at) } else { a.str(width, d, at) }),
            );
        }
    }
    for &how in Signed::ALL {
        let (mnemonic, size, log) = match how {
            Signed::BToW => ("ldrsb", Size::W, 0),
            Signed::BToX => ("ldrsb", Size::X, 0),
            Signed::HToW => ("ldrsh", Size::W, 1),
            Signed::HToX => ("ldrsh", Size::X, 1),
            Signed::WToX => ("ldrsw", Size::X, 2),
        };
        let register = |r| zr_name(size, r);
        every_address(
            &mut t,
            &format!("ldrs.{how:?}"),
            mnemonic,
            &register,
            log,
            true,
            &|a, d, at| zr!(d, d => a.ldrs(how, d, at)),
        );
    }
    t.finish();
}

fn vector_name(width: VWidth, number: u8) -> String {
    format!("{}{number}", lower(width))
}

#[test]
fn vector_loads_and_stores() {
    let mut t = Table::new("mem_v");
    for &width in VWidth::ALL {
        let register = |r| vector_name(width, r);
        for load in [false, true] {
            let mnemonic = if load { "ldr" } else { "str" };
            let form = format!("{mnemonic}.{width:?}");
            every_address(&mut t, &form, mnemonic, &register, width as u32, false, &|a, d, at| {
                if load {
                    a.ldr_v(width, v(d % 32), at)
                } else {
                    a.str_v(width, v(d % 32), at)
                }
            });
        }
    }
    t.finish();
}

#[test]
fn prefetches_and_unprivileged() {
    let mut t = Table::new("mem_other");
    // The other prefetch operations have the same place in the instruction as a data register.
    for &what in Prefetch::ALL {
        let name = lower(what);
        t.case("prfm", format!("prfm {name}, [x2, #64]"), |a| a.prfm(what, Addr::off(X2, 64)));
    }
    let register = |_| "pstl2strm".to_string();
    every_address(&mut t, "prfm", "prfm", &register, 3, false, &|a, _, at| a.prfm(Prefetch::Pstl2strm, at));
    for [d, n] in sweep::<2>() {
        for &width in Width::ALL {
            let size = if width == Width::X { Size::X } else { Size::W };
            let suffix = ["b", "h", "", ""][width as usize];
            let data = zr_name(size, d);
            let text = format!("ldtr{suffix} {data}, [{}, #-7]", base(n));
            t.case("ldtr", text, |a| zr!(d, d => a.ldtr(width, d, base_reg(n), -7)));
            let text = format!("sttr{suffix} {data}, [{}, #255]", base(n));
            t.case("sttr", text, |a| zr!(d, d => a.sttr(width, d, base_reg(n), 255)));
        }
        for &how in Signed::ALL {
            let size = if matches!(how, Signed::BToW | Signed::HToW) { Size::W } else { Size::X };
            let suffix = match how {
                Signed::BToW | Signed::BToX => "b",
                Signed::HToW | Signed::HToX => "h",
                Signed::WToX => "w",
            };
            let text = format!("ldtrs{suffix} {}, [{}, #-256]", zr_name(size, d), base(n));
            t.case("ldtrs", text, |a| zr!(d, d => a.ldtrs(how, d, base_reg(n), -256)));
        }
    }
    for offset in [-257, 256] {
        t.refuse(format!("ldtr x1, [x2, #{offset}]"), |a| a.ldtr(Width::X, X1, X2, offset));
    }
    // Literals.
    let reach = 1i64 << 20;
    for offset in [0, 8, -8, reach - 4, -reach] {
        for r in [0, 9, 31] {
            let (w, x) = (zr_name(Size::W, r), zr_name(Size::X, r));
            let to = Target::Rel(offset);
            t.case("ldr.literal.W", format!("ldr {w}, #{offset}"), |a| zr!(r, r => a.ldr_literal(Size::W, r, to)));
            t.case("ldr.literal.X", format!("ldr {x}, #{offset}"), |a| zr!(r, r => a.ldr_literal(Size::X, r, to)));
            t.case("ldrsw.literal", format!("ldrsw {x}, #{offset}"), |a| zr!(r, r => a.ldrsw_literal(r, to)));
        }
        for &width in VWidth::ALL {
            let text = format!("ldr {}, #{offset}", vector_name(width, 3));
            let write = |a: &mut Asm| a.ldr_v_literal(width, V3, Target::Rel(offset));
            if matches!(width, VWidth::B | VWidth::H) {
                t.refuse(text, write);
            } else {
                t.case("ldr.literal.v", text, write);
            }
        }
    }
    for r in 0..32 {
        let to = Target::Rel(16);
        t.case("ldr.literal.v", format!("ldr q{r}, #16"), |a| a.ldr_v_literal(VWidth::Q, v(r), to));
    }
    for offset in [reach, -reach - 4, 2] {
        t.refuse(format!("ldr x1, #{offset}"), |a| a.ldr_literal(Size::X, X1, Target::Rel(offset)));
    }
    t.finish();
}
