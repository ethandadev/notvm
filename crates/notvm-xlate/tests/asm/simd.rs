//! NEON operations on vectors.

use notvm_xlate::arm64::asm::*;

use crate::*;

/// `v3.16b`, or `v3.1q` and the like where no [`Arr`] says it.
fn reg(number: u8, arr: &str) -> String {
    format!("v{number}.{arr}")
}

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

/// The arrangement with lanes twice as wide that fills a register.
fn wider(arr: Arr) -> &'static str {
    match arr.lane() {
        Lane::B => "8h",
        Lane::H => "4s",
        Lane::S => "2d",
        Lane::D => "1q",
    }
}

fn lane_name(lane: Lane) -> &'static str {
    ["b", "h", "s", "d"][lane as usize]
}

/// Every register in every field for one arrangement that is taken, and every arrangement once: those the
/// assembler refuses, clang must refuse too.
fn every<const N: usize>(
    t: &mut Table,
    mnemonic: &str,
    text: impl Fn(Arr, [u8; N]) -> String,
    write: impl Fn(&mut Asm, Arr, [u8; N]) -> Result,
) {
    let held: [u8; N] = std::array::from_fn(|i| i as u8 + 1);
    for &arr in Arr::ALL {
        let form = format!("{mnemonic}.{}", arr_name(arr));
        if write(&mut Asm::new(), arr, held) == Err(Error::Form) {
            t.refuse(text(arr, held), |a| write(a, arr, held));
            continue;
        }
        for r in sweep::<N>() {
            t.case(&form, text(arr, r), |a| write(a, arr, r));
        }
    }
}

/// The text of an operation on registers of one arrangement.
fn same<const N: usize>(mnemonic: &str, arr: Arr, r: [u8; N], tail: &str) -> String {
    let registers: Vec<String> = r.iter().map(|&n| reg(n, arr_name(arr))).collect();
    format!("{mnemonic} {}{tail}", registers.join(", "))
}

#[test]
fn three_same() {
    let mut t = Table::new("vec");
    for &op in VecOp::ALL {
        let name = lower(op);
        every::<3>(
            &mut t,
            &name,
            |arr, r| same(&name, arr, r, ""),
            |a, arr, [d, n, m]| a.vec(op, arr, v(d), v(n), v(m)),
        );
    }
    for &op in VecRdm::ALL {
        let name = lower(op);
        every::<3>(
            &mut t,
            &name,
            |arr, r| same(&name, arr, r, ""),
            |a, arr, [d, n, m]| a.vec_rdm(op, arr, v(d), v(n), v(m)),
        );
    }
    for &op in VecLogic::ALL {
        let name = lower(op);
        every::<3>(
            &mut t,
            &name,
            |arr, r| same(&name, arr, r, ""),
            |a, arr, [d, n, m]| a.vec_logic(op, arr, v(d), v(n), v(m)),
        );
    }
    for &arr in Arr::ALL {
        if matches!(arr, Arr::B8 | Arr::B16) {
            for [d, n] in sweep::<2>() {
                let text = same("mov", arr, [d, n], "");
                t.case(&format!("mov.{}", arr_name(arr)), text, |a| a.vec_mov(arr, v(d), v(n)));
            }
        } else {
            // clang takes `mov` of any arrangement and writes that of bytes.
            t.refuse_ours("mov of wider lanes", |a| a.vec_mov(arr, V1, V2));
        }
    }
    for &op in VecFp::ALL {
        let name = lower(op);
        every::<3>(
            &mut t,
            &name,
            |arr, r| same(&name, arr, r, ""),
            |a, arr, [d, n, m]| a.vec_fp(op, arr, v(d), v(n), v(m)),
        );
    }
    for &op in VecPermute::ALL {
        let name = lower(op);
        every::<3>(
            &mut t,
            &name,
            |arr, r| same(&name, arr, r, ""),
            |a, arr, [d, n, m]| a.permute(op, arr, v(d), v(n), v(m)),
        );
    }
    for &op in VecDot::ALL {
        let name = lower(op);
        let text = |arr: Arr, [d, n, m]: [u8; 3]| {
            let bytes = if full(arr) { "16b" } else { "8b" };
            format!("{name} {}, {}, {}", reg(d, arr_name(arr)), reg(n, bytes), reg(m, bytes))
        };
        every::<3>(&mut t, &name, text, |a, arr, [d, n, m]| a.vec_dot(op, arr, v(d), v(n), v(m)));
    }
    t.finish();
}

#[test]
fn two_registers() {
    let mut t = Table::new("vec_unary");
    for &op in VecUnary::ALL {
        let debug = lower(op);
        // "Cmeqz" is `cmeq ..., #0`.
        let zero =
            matches!(op, VecUnary::Cmeqz | VecUnary::Cmgtz | VecUnary::Cmgez | VecUnary::Cmltz | VecUnary::Cmlez);
        let name = if zero { &debug[..debug.len() - 1] } else { &debug[..] };
        let pairs = matches!(op, VecUnary::Saddlp | VecUnary::Uaddlp | VecUnary::Sadalp | VecUnary::Uadalp);
        let text = |arr: Arr, [d, n]: [u8; 2]| {
            if pairs {
                // The destination's lanes are twice as wide, in a register of the same width.
                let into = match (arr.lane(), full(arr)) {
                    (Lane::B, false) => "4h",
                    (Lane::B, true) => "8h",
                    (Lane::H, false) => "2s",
                    (Lane::H, true) => "4s",
                    (Lane::S, false) => "1d",
                    (Lane::S, true) => "2d",
                    (Lane::D, _) => "1q",
                };
                format!("{name} {}, {}", reg(d, into), reg(n, arr_name(arr)))
            } else {
                same(name, arr, [d, n], if zero { ", #0" } else { "" })
            }
        };
        every::<2>(&mut t, &debug, text, |a, arr, [d, n]| a.vec_unary(op, arr, v(d), v(n)));
    }
    for &op in VecFpUnary::ALL {
        let debug = lower(op);
        let zero = matches!(
            op,
            VecFpUnary::Fcmeqz | VecFpUnary::Fcmgtz | VecFpUnary::Fcmgez | VecFpUnary::Fcmltz | VecFpUnary::Fcmlez
        );
        let name = if zero { &debug[..debug.len() - 1] } else { &debug[..] };
        let tail = if zero { ", #0.0" } else { "" };
        every::<2>(
            &mut t,
            &debug,
            |arr, r| same(name, arr, r, tail),
            |a, arr, [d, n]| a.vec_fp_unary(op, arr, v(d), v(n)),
        );
    }
    for &op in VecEstimate::ALL {
        let name = lower(op);
        every::<2>(
            &mut t,
            &name,
            |arr, r| same(&name, arr, r, ""),
            |a, arr, [d, n]| a.vec_estimate(op, arr, v(d), v(n)),
        );
    }
    for &op in Aes::ALL {
        for [d, n] in sweep::<2>() {
            let name = lower(op);
            t.case(&name, same(&name, Arr::B16, [d, n], ""), |a| {
                a.aes(op, v(d), v(n));
                Ok(())
            });
        }
    }
    t.finish();
}

#[test]
fn widening_and_narrowing() {
    let mut t = Table::new("vec_widen");
    let high = |arr: Arr| if full(arr) { "2" } else { "" };
    for &op in VecNarrow::ALL {
        let name = lower(op);
        let text = |arr: Arr, [d, n]: [u8; 2]| {
            format!("{name}{} {}, {}", high(arr), reg(d, arr_name(arr)), reg(n, wider(arr)))
        };
        every::<2>(&mut t, &name, text, |a, arr, [d, n]| a.vec_narrow(op, arr, v(d), v(n)));
    }
    let shll = |arr: Arr, [d, n]: [u8; 2]| {
        let by = 8 << arr.lane() as u32;
        format!("shll{} {}, {}, #{by}", high(arr), reg(d, wider(arr)), reg(n, arr_name(arr)))
    };
    every::<2>(&mut t, "shll", shll, |a, arr, [d, n]| a.shll(arr, v(d), v(n)));
    let long =
        |arr: Arr, [d, n]: [u8; 2]| format!("fcvtl{} {}, {}", high(arr), reg(d, wider(arr)), reg(n, arr_name(arr)));
    every::<2>(&mut t, "fcvtl", long, |a, arr, [d, n]| a.fcvtl(arr, v(d), v(n)));
    for (name, odd) in [("fcvtn", false), ("fcvtxn", true)] {
        let text = |arr: Arr, [d, n]: [u8; 2]| {
            format!("{name}{} {}, {}", high(arr), reg(d, arr_name(arr)), reg(n, wider(arr)))
        };
        every::<2>(&mut t, name, text, |a, arr, [d, n]| a.fcvtn(arr, odd, v(d), v(n)));
    }
    for &op in VecWiden::ALL {
        let name = lower(op);
        let text = |arr: Arr, [d, n, m]: [u8; 3]| {
            let (narrow, wide, two) = (arr_name(arr), wider(arr), high(arr));
            match op {
                VecWiden::Saddw | VecWiden::Uaddw | VecWiden::Ssubw | VecWiden::Usubw => {
                    format!("{name}{two} {}, {}, {}", reg(d, wide), reg(n, wide), reg(m, narrow))
                }
                VecWiden::Addhn | VecWiden::Raddhn | VecWiden::Subhn | VecWiden::Rsubhn => {
                    format!("{name}{two} {}, {}, {}", reg(d, narrow), reg(n, wide), reg(m, wide))
                }
                _ => format!("{name}{two} {}, {}, {}", reg(d, wide), reg(n, narrow), reg(m, narrow)),
            }
        };
        every::<3>(&mut t, &name, text, |a, arr, [d, n, m]| a.vec_widen(op, arr, v(d), v(n), v(m)));
    }
    t.finish();
}

#[test]
fn reductions_and_tables() {
    let mut t = Table::new("vec_across");
    for &op in VecAcross::ALL {
        let name = lower(op);
        let text = |arr: Arr, [d, n]: [u8; 2]| {
            let mut to = arr.lane() as usize;
            if matches!(op, VecAcross::Saddlv | VecAcross::Uaddlv) {
                to += 1;
            }
            let to = ["b", "h", "s", "d", "q"][to];
            format!("{name} {to}{d}, {}", reg(n, arr_name(arr)))
        };
        every::<2>(&mut t, &name, text, |a, arr, [d, n]| a.across(op, arr, v(d), v(n)));
    }
    for &op in VecFpAcross::ALL {
        let name = lower(op);
        let text =
            |arr: Arr, [d, n]: [u8; 2]| format!("{name} {}{d}, {}", lane_name(arr.lane()), reg(n, arr_name(arr)));
        every::<2>(&mut t, &name, text, |a, arr, [d, n]| a.fp_across(op, arr, v(d), v(n)));
    }
    for &op in Pairwise::ALL {
        let name = lower(op);
        for &size in Precision::ALL {
            for [d, n] in sweep::<2>() {
                let two = format!("2{}", lower(size));
                let text = format!("{name} {}{d}, {}", lower(size), reg(n, &two));
                t.either(&format!("{name}.{size:?}"), text, |a| a.pairwise(op, size, v(d), v(n)));
            }
        }
    }
    let ext = |arr: Arr, [d, n, m]: [u8; 3]| same("ext", arr, [d, n, m], ", #5");
    every::<3>(&mut t, "ext", ext, |a, arr, [d, n, m]| a.ext(arr, v(d), v(n), v(m), 5));
    for (arr, bytes) in [(Arr::B8, 8), (Arr::B16, 16)] {
        for from in 0..bytes {
            let text = same("ext", arr, [1, 2, 3], &format!(", #{from}"));
            t.case("ext.from", text, |a| a.ext(arr, V1, V2, V3, from));
        }
        // clang takes this and starts from 0.
        t.refuse_ours("ext past the first register", |a| a.ext(arr, V1, V2, V3, bytes));
    }
    for (name, keep) in [("tbl", false), ("tbx", true)] {
        for registers in 1..=4 {
            let text = |arr: Arr, [d, n, m]: [u8; 3]| {
                let list: Vec<String> = (0..registers as u8).map(|i| reg((n + i) % 32, "16b")).collect();
                let a = arr_name(arr);
                format!("{name} {}, {{{}}}, {}", reg(d, a), list.join(", "), reg(m, a))
            };
            every::<3>(&mut t, &format!("{name}{registers}"), text, |a, arr, [d, n, m]| {
                a.tbl(keep, arr, v(d), v(n), registers, v(m))
            });
        }
        for registers in [0, 5] {
            t.refuse_ours("tbl of no or five registers", |a| a.tbl(keep, Arr::B16, V1, V2, registers, V3));
        }
    }
    t.finish();
}
