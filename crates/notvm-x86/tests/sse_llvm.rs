//! The SIMD decoder against LLVM's disassembler, on every opcode of the 0F, 0F38 and 0F3A maps with
//! every mandatory prefix, both kinds of address and both widths. It needs clang and objdump from
//! Xcode, so it runs only when asked:
//!
//!     cargo test -p notvm-x86 --test sse_llvm -- --ignored --nocapture
//!
//! Lengths and names must agree for everything the decoder knows. The other way round, whatever LLVM
//! reads with an XMM or MMX register in it must be known, or be one of the extensions this processor
//! does not have.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::process::Command;

use notvm_x86::{decode, Insn, Mode};

const SLOT: usize = 32;

fn strings() -> Vec<[u8; 16]> {
    let mut all = Vec::new();
    for prefix in [&[][..], &[0x66], &[0xf3], &[0xf2], &[0x66, 0xf2]] {
        for rex in [0, 0x48] {
            for map in [&[0x0f][..], &[0x0f, 0x38], &[0x0f, 0x3a]] {
                for opcode in 0..=255u8 {
                    // Memory, then registers; then each group.
                    for modrm in
                        [0x0b, 0xca, 0x13, 0xd1, 0x1b, 0xd9, 0x23, 0xe1, 0x2b, 0xe9, 0x33, 0xf1, 0x3b, 0xf9, 0x03, 0xc1]
                    {
                        let mut bytes = [0u8; 16];
                        let mut code = prefix.to_vec();
                        if rex != 0 {
                            code.push(rex);
                        }
                        code.extend_from_slice(map);
                        code.extend([opcode, modrm, 1]);
                        bytes[..code.len()].copy_from_slice(&code);
                        all.push(bytes);
                    }
                }
            }
        }
    }
    all
}

/// What objdump printed first in each slot: the length and the text.
fn disassemble(strings: &[[u8; 16]]) -> Vec<Option<(usize, String)>> {
    let directory = std::env::temp_dir().join(format!("notvm-x86-sse-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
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
    run(Command::new("clang").args(["-c", "-target", "x86_64-unknown-linux", "-o"]).arg(&to).arg(&from));
    let text = run(Command::new("objdump").args(["-d", "--triple=x86_64-unknown-linux"]).arg(&to));
    std::fs::remove_dir_all(&directory).unwrap();
    let mut found = vec![None; strings.len()];
    for line in String::from_utf8_lossy(&text).lines() {
        let Some((address, rest)) = line.split_once(':') else { continue };
        let Ok(address) = usize::from_str_radix(address.trim(), 16) else { continue };
        if address % SLOT != 0 {
            continue;
        }
        let rest = rest.trim_start_matches(' ');
        let (bytes, text) = rest.split_once('\t').unwrap_or((rest, ""));
        found[address / SLOT] = Some((bytes.split_whitespace().count(), text.trim().replace('\t', " ")));
    }
    found
}

/// The mnemonic without the words objdump puts for prefixes.
fn mnemonic(text: &str) -> &str {
    text.split_whitespace()
        .find(|w| {
            !matches!(*w, "rep" | "repne" | "repz" | "repnz" | "data16" | "lock" | "xacquire" | "xrelease")
                && !w.starts_with("rex")
        })
        .unwrap_or("")
}

/// AT&T's spellings of the decoder's names.
fn same(llvm: &str, i: &Insn) -> bool {
    let Some(v) = i.vector else { return false };
    let (base, shape) = v.name();
    let name = format!("{base}{shape}");
    let suffixed = |n: &str| llvm == n || llvm.strip_prefix(n).is_some_and(|s| matches!(s, "l" | "q" | "b" | "w"));
    // CMPEQPS and the like carry the predicate in the middle.
    if base == "cmp" {
        return llvm.starts_with("cmp") && llvm.ends_with(shape);
    }
    if base == "pclmulqdq" {
        return llvm.starts_with("pclmul");
    }
    // The double shape of MOVQ-like names, and Intel's for the 64-bit forms.
    suffixed(&name)
        || name == "movd" && llvm == "movq"
        || base == "fxsave" && llvm.starts_with("fxsave")
        || base == "fxrstor" && llvm.starts_with("fxrstor")
}

/// Extensions beyond SSE4.2 that also use these registers or this room.
fn not_ours(llvm: &str) -> bool {
    [
        "sha",
        "gf2p8",
        "aesenc128",
        "aesdec128",
        "aesenc256",
        "aesdec256",
        "aesencwide",
        "aesdecwide",
        "loadiwkey",
        "encodekey",
        "extrq",
        "insertq",
        "movntsd",
        "movntss",
        "pi2f",
        "pf2i",
        "movbe",
        "adcx",
        "adox",
        "movdir",
        "enqcmd",
        "wrss",
        "wruss",
        "urdmsr",
        "uwrmsr",
        "aadd",
        "aand",
        "aor",
        "axor",
    ]
    .iter()
    .any(|w| llvm.starts_with(w))
}

#[test]
#[ignore = "needs Xcode's clang and objdump"]
fn every_opcode_agrees_with_llvm() {
    let strings = strings();
    let mut wrong = BTreeSet::new();
    // A form: the mnemonic, the kind of register and whether an operand is in memory.
    let form =
        |word: &str, text: &str| (word.to_string(), text.contains("%xmm"), text.contains("%mm"), text.contains('('));
    let mut known = BTreeSet::new();
    let mut unknown = std::collections::BTreeMap::new();
    let mut read = 0;
    for chunk in strings.chunks(50_000) {
        for (s, llvm) in chunk.iter().zip(disassemble(chunk)) {
            let Some((length, text)) = llvm else { continue };
            if text.is_empty() || text.contains("<unknown>") {
                continue;
            }
            let ours = decode(s, Mode::Long64).expect("16 bytes are enough");
            let word = mnemonic(&text);
            if let Some(v) = ours.vector {
                read += 1;
                known.insert(form(word, &text));
                if usize::from(ours.len) != length || !same(word, &ours) {
                    wrong.insert(format!("{word} {length}: ours {:?} {}", v.name(), ours.len));
                }
            } else if (text.contains("%xmm") || text.contains("%mm")) && !word.starts_with('v') && !not_ours(word) {
                unknown.entry(form(word, &text)).or_insert_with(|| format!("{:02x?} {text}", &s[..length]));
            }
        }
    }
    // LLVM reads many instructions with a prefix that is not theirs, which the processor refuses:
    // only a form that is nowhere known is missing.
    for (what, example) in unknown {
        if !known.contains(&what) {
            wrong.insert(format!("not known: {what:?} {example}"));
        }
    }
    println!("{} strings, {read} known, {} forms", strings.len(), known.len());
    for w in wrong.iter().take(80) {
        println!("  {w}");
    }
    assert!(wrong.is_empty(), "{} differences", wrong.len());
}
