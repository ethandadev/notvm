//! The cases recorded for notvm-x86's SSE reference test, over translated code and the interpreter.

use std::collections::BTreeMap;

use notvm_x86::{decode, Mode, Operand};
use notvm_xlate::Order;

use super::{lockstep, processor, Host, Skipped, Start, CODE, DATA, REGION};

const WINDOW: usize = 32;
const STATE: usize = 144;
const RECORD: usize = 16 + 2 * STATE;

/// As notvm-x86's tests have them.
#[derive(Clone, PartialEq, Debug)]
pub struct State {
    xmm: [u128; 4],
    mm: [u64; 2],
    gpr: [u64; 3],
    mxcsr: u32,
    flags: u32,
    mem: [u8; WINDOW],
}

#[derive(Clone)]
pub struct Case {
    code: Vec<u8>,
    state: State,
}

#[path = "../../../notvm-x86/tests/sse/file.rs"]
#[allow(dead_code)]
mod file;

pub fn recorded(host: &mut Host, order: Order) {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/x86/recorded/sse.bin");
    let cases = file::read(&std::fs::read(path).unwrap());
    assert!(cases.len() >= 1_000);
    // For each instruction: cases translated, and left to the interpreter.
    let mut table: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut wrong: BTreeMap<String, String> = BTreeMap::new();
    for (case, _) in &cases {
        let insn = decode(&case.code, Mode::Long64).expect("an instruction");
        let name = insn.vector.map_or(String::new(), |v| format!("{}{}", v.name().0, v.name().1));
        let s = &case.state;
        let mut gpr = [0; 16];
        gpr[..3].copy_from_slice(&s.gpr);
        (gpr[3], gpr[7]) = (DATA, DATA);
        let mut xmm = [0; 16];
        for (n, v) in [0, 1, 2, 8].into_iter().zip(s.xmm) {
            xmm[n] = v;
        }
        let mut data = vec![0; REGION];
        data[..WINDOW].copy_from_slice(&s.mem);
        let start = Start { gpr, flags: s.flags.into(), fs: 0, gs: 0, data, xmm };
        let mut cpu = processor(&start);
        cpu.mxcsr = s.mxcsr;
        let row = table.entry(name.clone()).or_default();
        match lockstep(host, &cpu, &start.data, &case.code, order, true) {
            Ok(Ok(ran)) => {
                assert!(!ran.refused, "{:02x?}: refused", case.code);
                row.0 += 1;
            }
            Ok(Err(why)) => {
                wrong.entry(name).or_insert(why);
            }
            Err(Skipped::NotTranslated) => row.1 += 1,
            Err(Skipped::Crosses16) => {}
        }
        // What has no floating-point arithmetic, MMX or 16-byte ordered store must be translated.
        let may_be_left = insn.operands.iter().any(|o| matches!(o, Operand::Mmx(_)))
            || order == Order::Acquire && matches!(insn.operands[0], Operand::Mem { size: 16, .. });
        if row.1 != 0 && row.0 != 0 && !may_be_left {
            let translated =
                notvm_xlate::translate(&notvm_xlate::Block { start: CODE, mode: Mode::Long64, insns: &[insn] }, order);
            assert_eq!(translated.done, 1, "{:02x?} was not translated", case.code);
        }
    }
    println!("recorded SSE cases, {order:?}: translated and without a difference, by instruction:");
    let all = |pick: fn(&(usize, usize)) -> usize| table.values().map(pick).sum::<usize>();
    let done: Vec<String> = table.iter().filter(|(_, r)| r.0 != 0).map(|(n, r)| format!("{n} {}", r.0)).collect();
    println!("  {}", done.join(", "));
    let left: Vec<String> = table.iter().filter(|(_, r)| r.1 != 0).map(|(n, r)| format!("{n} {}", r.1)).collect();
    println!("  left to the interpreter: {}", left.join(", "));
    println!("  {} cases translated, {} left", all(|r| r.0), all(|r| r.1));
    for (name, why) in &wrong {
        println!("{name}: {why}");
    }
    assert!(wrong.is_empty(), "{} kinds differ", wrong.len());
}
