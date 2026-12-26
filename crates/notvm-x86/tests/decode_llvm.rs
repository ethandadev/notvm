//! Lengths and names against LLVM's disassembler, on random strings. It needs clang and objdump from
//! Xcode, so it runs only when asked:
//!
//!     cargo test -p notvm-x86 --release --test decode_llvm -- --ignored --nocapture
//!
//! `X86_STRINGS` sets how many strings each mode gets. A string is compared only when LLVM finds an
//! instruction in it. Names are compared for the instructions that are decoded with operands.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use notvm_x86::{decode, Insn, Mode, Op};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

/// 16 random bytes, then enough NOPs that the disassembler is back in step at the next string.
const SLOT: usize = 32;

fn string(random: &mut Random, long: bool) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&random.next().to_le_bytes());
    bytes[8..].copy_from_slice(&random.next().to_le_bytes());
    // Half of the strings look like code: a prefix or two, then an opcode.
    if random.next().is_multiple_of(2) {
        let mut at = 0;
        if random.next().is_multiple_of(4) {
            bytes[at] = [0x66, 0x67, 0xf0, 0xf2, 0xf3, 0x64][(random.next() % 6) as usize];
            at += 1;
        }
        if long && random.next().is_multiple_of(2) {
            bytes[at] = 0x40 | (random.next() % 16) as u8;
            at += 1;
        }
        if random.next().is_multiple_of(3) {
            bytes[at] = 0x0f;
        }
    }
    bytes
}

/// What objdump printed first in each slot: the length and the text.
fn disassemble(strings: &[[u8; 16]], target: &str, directory: &Path) -> Vec<Option<(usize, String)>> {
    let mut source = String::from(".text\n");
    for s in strings {
        source.push_str(".byte ");
        for b in s {
            write!(source, "{b},").unwrap();
        }
        source.push_str("144,144,144,144,144,144,144,144,144,144,144,144,144,144,144,144\n");
    }
    let (from, to) = (directory.join("strings.s"), directory.join("strings.o"));
    std::fs::write(&from, source).unwrap();
    let run = |c: &mut Command| {
        let out = c.output().expect("Xcode's tools");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        out.stdout
    };
    let clang_target = target.replace("-code16", "");
    run(Command::new("clang").args(["-c", "-target", &clang_target, "-o"]).arg(&to).arg(&from));
    let text = run(Command::new("objdump").args(["-d", &format!("--triple={target}")]).arg(&to));
    let mut found = vec![None; strings.len()];
    for line in String::from_utf8_lossy(&text).lines() {
        let Some((address, rest)) = line.split_once(':') else { continue };
        let Ok(address) = usize::from_str_radix(address.trim(), 16) else { continue };
        if address % SLOT != 0 {
            continue;
        }
        let rest = rest.trim_start_matches(' ');
        let (bytes, text) = rest.split_once('\t').unwrap_or((rest, ""));
        let length = bytes.split_whitespace().count();
        found[address / SLOT] = Some((length, text.trim().to_string()));
    }
    found
}

const PREFIX_WORDS: [&str; 15] = [
    "lock", "rep", "repe", "repne", "xacquire", "xrelease", "data16", "data32", "addr16", "addr32", "cs", "ds", "es",
    "ss", "notrack",
];

/// Whether LLVM's mnemonic is the decoder's, allowing for AT&T's size suffixes and other spellings.
fn same_name(llvm: &str, i: &Insn) -> bool {
    use Op::*;
    let mnemonic = llvm
        .split_whitespace()
        .find(|w| !PREFIX_WORDS.contains(w) && !w.starts_with("rex") && !matches!(*w, "fs" | "gs" | "bnd"))
        .unwrap_or("");
    let sized = |base: &str| {
        mnemonic == base || mnemonic.strip_prefix(base).is_some_and(|s| matches!(s, "b" | "w" | "l" | "q" | "d"))
    };
    match i.op {
        Jcc => mnemonic.starts_with('j'),
        Setcc => mnemonic.starts_with("set"),
        Cmovcc => mnemonic.starts_with("cmov"),
        Movzx => mnemonic.starts_with("movz"),
        Movsx | Movsxd => mnemonic.starts_with("movs"),
        Mov => sized("mov") || mnemonic.starts_with("movabs"),
        Cbw => matches!(mnemonic, "cbtw" | "cwtl" | "cltq"),
        Cwd => matches!(mnemonic, "cwtd" | "cltd" | "cqto"),
        Cmpxchg8b => matches!(mnemonic, "cmpxchg8b" | "cmpxchg16b"),
        Movs | Cmps | Stos | Lods | Scas | Ins | Outs => sized(i.op.name()),
        Int3 => mnemonic == "int3",
        Ret => sized("ret"),
        Loop | Loope | Loopne => sized(i.op.name()),
        Jcxz => matches!(mnemonic, "jcxz" | "jecxz" | "jrcxz"),
        CallFar => mnemonic.starts_with("lcall"),
        JmpFar => mnemonic.starts_with("ljmp"),
        RetFar => mnemonic.starts_with("lret"),
        Iret => mnemonic.starts_with("iret"),
        Sysret | Sysexit => mnemonic.starts_with(i.op.name()),
        Pushf | Popf => sized(i.op.name()) || mnemonic == format!("{}d", i.op.name()),
        Pusha | Popa => mnemonic.starts_with(i.op.name()),
        Nop => sized("nop") || sized("xchg"),
        op => sized(op.name()),
    }
}

/// Where LLVM and this decoder are meant to differ, and why.
fn expected(mode: Mode, bytes: &[u8], llvm: &str, i: &Insn) -> Option<&'static str> {
    let word = |w: &str| llvm.split_whitespace().any(|t| t.starts_with(w));
    if mode == Mode::Long64 {
        let first = bytes
            .iter()
            .find(|&&b| !matches!(b, 0x26 | 0x2e | 0x36 | 0x3e | 0x40..=0x4f | 0x64..=0x67 | 0xf0 | 0xf2 | 0xf3));
        if first == Some(&0xd5) {
            return Some("APX's REX2 prefix, which this processor does not have");
        }
    }
    if mode == Mode::Long64 && bytes.contains(&0x66) && matches!(i.op, Op::Jcc | Op::Jmp | Op::Call) {
        return Some("66 on a near branch: ignored as on Intel, where LLVM follows AMD");
    }
    // 8F with a map of 8 or more in the next byte.
    if bytes.windows(2).any(|w| w[0] == 0x8f && w[1] & 0x1f >= 8) && i.op == Op::Invalid {
        return Some("AMD's XOP and SSE4a");
    }
    if i.op == Op::Vex && (word("{nf}") || (16..32).any(|n| llvm.contains(&format!("%r{n}")))) {
        return Some("APX's EVEX forms, which this processor does not have");
    }
    if mode != Mode::Long64 && i.op == Op::Jcc && i.rep.is_some() {
        return Some("LLVM drops 66 on a branch that also has F2 or F3");
    }
    if ["xcrypt", "xsha", "xstore", "montmul"].iter().any(|w| word(w)) {
        return Some("VIA's own instructions");
    }
    if ["vpcom", "insertq", "extrq"].iter().any(|w| word(w)) {
        return Some("AMD's XOP and SSE4a");
    }
    if i.op == Op::Invalid && (word("xbegin") || word("xabort")) {
        return Some("transactions, which this processor does not have");
    }
    if i.op == Op::Invalid && (word("lock") || llvm.split('#').next().is_some_and(|t| t.trim_end().ends_with("%cs"))) {
        return Some("LLVM reads what the processor refuses with #UD");
    }
    if i.op == Op::Pause && word("xchg") {
        return Some("F3 REX.W 90 is PAUSE to the processor");
    }
    None
}

#[test]
#[ignore = "needs Xcode's clang and objdump, and takes minutes"]
fn lengths_and_names_agree_with_llvm() {
    let total: usize = std::env::var("X86_STRINGS").ok().and_then(|v| v.parse().ok()).unwrap_or(200_000);
    let directory = std::env::temp_dir().join(format!("notvm-x86-llvm-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let mut failed = 0;
    for (mode, target) in [
        (Mode::Long64, "x86_64-unknown-linux"),
        (Mode::Prot32, "i386-unknown-linux"),
        (Mode::Real16, "i386-unknown-linux-code16"),
    ] {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        let (mut compared, mut lengths, mut names) = (0, 0, 0);
        let mut differences: BTreeMap<String, (usize, String)> = BTreeMap::new();
        let mut allowed: BTreeMap<&str, usize> = BTreeMap::new();
        let mut left = total;
        while left > 0 {
            let strings: Vec<_> = (0..left.min(100_000)).map(|_| string(&mut random, mode == Mode::Long64)).collect();
            left -= strings.len();
            for (s, llvm) in strings.iter().zip(disassemble(&strings, target, &directory)) {
                let Some((length, text)) = llvm else { continue };
                // A line of prefixes alone, or bytes LLVM does not know.
                if text.is_empty()
                    || text.contains("<unknown>")
                    || text.split_whitespace().all(|w| PREFIX_WORDS.contains(&w) || w.starts_with("rex"))
                {
                    continue;
                }
                compared += 1;
                let ours = decode(s, mode).expect("16 bytes are enough");
                let bad_length = usize::from(ours.len) != length;
                let named =
                    !matches!(ours.op, Op::System | Op::Absent | Op::Hint | Op::X87 | Op::Simd | Op::Vex | Op::Other);
                let bad_name = !bad_length && named && !same_name(&text, &ours);
                if bad_length || bad_name {
                    if let Some(why) = expected(mode, s, &text, &ours) {
                        *allowed.entry(why).or_default() += 1;
                        continue;
                    }
                }
                lengths += usize::from(bad_length);
                names += usize::from(bad_name);
                if bad_length || bad_name {
                    let word = text.split_whitespace().next().unwrap_or("").to_string();
                    let key = format!("{} {word} / ours {:?}", if bad_length { "length" } else { "name" }, ours.op);
                    let example = format!(
                        "{:02x?} LLVM {length} \"{text}\", ours {}",
                        &s[..length.max(usize::from(ours.len)).min(16)],
                        ours.len
                    );
                    differences.entry(key).or_insert((0, example)).0 += 1;
                }
            }
        }
        println!("{mode:?}: {total} strings, {compared} LLVM reads, {lengths} lengths and {names} names differ");
        for (why, count) in &allowed {
            println!("  {count:6} expected: {why}");
        }
        for (key, (count, example)) in &differences {
            println!("  {count:6} {key}: {example}");
        }
        failed += lengths + names;
    }
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(failed, 0, "differences without a reason");
}
