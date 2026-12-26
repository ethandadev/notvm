//! LD1, ST1 and LD1R.

use notvm_xlate::arm64::asm::*;

use crate::*;

const LANE: [&str; 4] = ["b", "h", "s", "d"];
const ARR: [(Arr, &str); 8] = [
    (Arr::B8, "8b"),
    (Arr::B16, "16b"),
    (Arr::H4, "4h"),
    (Arr::H8, "8h"),
    (Arr::S2, "2s"),
    (Arr::S4, "4s"),
    (Arr::D1, "1d"),
    (Arr::D2, "2d"),
];

/// What follows the address, and our name for it. `bytes` is what the access moves.
fn after(kind: u8, m: u8, bytes: u32) -> (String, After) {
    match kind {
        0 => (String::new(), After::Nothing),
        1 => (format!(", #{bytes}"), After::Bytes),
        _ => (format!(", x{m}"), After::Reg(Reg::new(m).unwrap())),
    }
}

#[test]
fn structures() {
    let mut t = Table::new("vec_mem");
    for (load, mnemonic) in [(true, "ld1"), (false, "st1")] {
        for (arr, name) in ARR {
            let size = if matches!(arr, Arr::B16 | Arr::H8 | Arr::S4 | Arr::D2) { 16 } else { 8 };
            for registers in 1..=4u32 {
                let list = |first: u8| {
                    let all: Vec<String> =
                        (0..registers as u8).map(|i| format!("v{}.{name}", (first + i) % 32)).collect();
                    format!("{{{}}}", all.join(", "))
                };
                let write = |a: &mut Asm, d: u8, n: u8, then| {
                    if load {
                        a.ld1(arr, v(d), registers, base_reg(n), then)
                    } else {
                        a.st1(arr, v(d), registers, base_reg(n), then)
                    }
                };
                let form = format!("{mnemonic}.{registers}.{name}");
                for kind in 0..3 {
                    for [d, n] in sweep::<2>() {
                        let (tail, then) = after(kind, 5, size * registers);
                        let text = format!("{mnemonic} {}, [{}]{tail}", list(d % 32), base(n));
                        t.case(&form, text, |a| write(a, d % 32, n, then));
                    }
                }
                for m in 0..31 {
                    let (tail, then) = after(2, m, 0);
                    t.case(&form, format!("{mnemonic} {}, [x2]{tail}", list(1)), |a| write(a, 1, 2, then));
                }
            }
            for registers in [0, 5] {
                t.refuse_ours("ld1 of no or five registers", |a| {
                    if load {
                        a.ld1(arr, V1, registers, X2, After::Nothing)
                    } else {
                        a.st1(arr, V1, registers, X2, After::Nothing)
                    }
                });
            }
        }
        for &lane in Lane::ALL {
            let l = LANE[lane as usize];
            let count = 16 >> lane as u32;
            let form = format!("{mnemonic}.lane.{l}");
            let write = |a: &mut Asm, d: u8, index, n: u8, then| {
                if load {
                    a.ld1_lane(lane, v(d), index, base_reg(n), then)
                } else {
                    a.st1_lane(lane, v(d), index, base_reg(n), then)
                }
            };
            for kind in 0..3 {
                let (tail, then) = after(kind, 7, 1 << lane as u32);
                for index in 0..count {
                    let text = format!("{mnemonic} {{v1.{l}}}[{index}], [x2]{tail}");
                    t.case(&form, text, |a| write(a, 1, index, 2, then));
                }
                for [d, n] in sweep::<2>() {
                    let text = format!("{mnemonic} {{v{}.{l}}}[1], [{}]{tail}", d % 32, base(n));
                    t.case(&form, text, |a| write(a, d % 32, 1, n, then));
                }
            }
            t.refuse(format!("{mnemonic} {{v1.{l}}}[{count}], [x2]"), |a| write(a, 1, count, 2, After::Nothing));
        }
    }
    for (arr, name) in ARR {
        let form = format!("ld1r.{name}");
        for kind in 0..3 {
            let (tail, then) = after(kind, 7, 1 << arr.lane() as u32);
            for [d, n] in sweep::<2>() {
                let text = format!("ld1r {{v{}.{name}}}, [{}]{tail}", d % 32, base(n));
                t.case(&form, text, |a| {
                    a.ld1r(arr, v(d % 32), base_reg(n), then);
                    Ok(())
                });
            }
        }
    }
    t.finish();
}
