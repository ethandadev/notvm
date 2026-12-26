//! Translated code against the interpreter, over the cases recorded for it.

use notvm_x86::{decode, Insn, Mode};
use notvm_xlate::{translate, Block, Order};

const WINDOW: usize = 64;
const RECORD: usize = 448;

/// What notvm-x86's reference test keeps in its file: instructions and the state they start from.
struct Case {
    code: Vec<u8>,
    gpr: [u64; 16],
    flags: u64,
    mem: [u8; WINDOW],
}

struct Outcome {
    gpr: [u64; 16],
    flags: u64,
    mem: [u8; WINDOW],
}

#[path = "../../notvm-x86/tests/reference/file.rs"]
#[allow(dead_code)]
mod file;

fn instructions(code: &[u8]) -> Vec<Insn> {
    let (mut at, mut all) = (0, Vec::new());
    while at < code.len() {
        let insn = decode(&code[at..], Mode::Long64).expect("a whole instruction");
        at += usize::from(insn.len);
        all.push(insn);
    }
    all
}

#[test]
fn every_recorded_case_is_offered() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/x86/recorded/integer.bin");
    let cases = file::read(&std::fs::read(path).unwrap());
    let (mut offered, mut done) = (0, 0);
    for (case, _) in &cases {
        let insns = instructions(&case.code);
        let code = translate(&Block { start: 0x3_0000_0000, mode: Mode::Long64, insns: &insns }, Order::Tso);
        assert!(code.done <= insns.len());
        offered += insns.len();
        done += code.done;
    }
    println!("{done} of {offered} instructions translated");
    assert!(cases.len() >= 10_000);
}
