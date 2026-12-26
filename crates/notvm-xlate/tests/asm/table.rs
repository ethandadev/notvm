//! The cases of one table, and the two ways of checking them.

use std::fmt::Write;
use std::path::PathBuf;
use std::process::Command;

use notvm_xlate::arm64::asm::*;

pub struct Table {
    name: &'static str,
    /// Form, text and our word, in the order made.
    cases: Vec<(String, String, u32)>,
    /// Text that neither assembler may take.
    refused: Vec<String>,
}

impl Table {
    pub fn new(name: &'static str) -> Table {
        Table { name, cases: Vec::new(), refused: Vec::new() }
    }

    /// One instruction: `text` for clang, `write` for us.
    #[track_caller]
    pub fn case(&mut self, form: &str, text: String, write: impl FnOnce(&mut Asm) -> Result) {
        let mut asm = Asm::new();
        if let Err(error) = write(&mut asm) {
            panic!("`{text}` refused: {error:?}");
        }
        assert_eq!(asm.words().len(), 1, "`{text}`");
        self.cases.push((form.replace(' ', "_"), text, asm.words()[0]));
    }

    /// An instruction we must not write. `text` is what clang must refuse too.
    #[track_caller]
    pub fn refuse(&mut self, text: String, write: impl FnOnce(&mut Asm) -> Result) {
        self.refuse_ours(&text, write);
        self.refused.push(text);
    }

    /// The same where clang has no way to say it, or says something else with it.
    #[track_caller]
    pub fn refuse_ours(&mut self, what: &str, write: impl FnOnce(&mut Asm) -> Result) {
        let mut asm = Asm::new();
        let result = write(&mut asm);
        assert!(result.is_err(), "`{what}` was written as {:08x?}", asm.words());
        assert!(asm.words().is_empty(), "`{what}` wrote {:08x?} and then failed", asm.words());
    }

    /// A case where the assembler has the form, and one to refuse where it says it has not.
    #[track_caller]
    pub fn either(&mut self, form: &str, text: String, write: impl Fn(&mut Asm) -> Result) {
        if write(&mut Asm::new()) == Err(Error::Form) {
            self.refuse(text, write);
        } else {
            self.case(form, text, write);
        }
    }

    pub fn finish(self) {
        let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/asm/{}.tbl", self.name));
        if std::env::var_os("XLATE_CLANG").is_some() {
            let theirs = self.clang();
            self.compare(&theirs);
            std::fs::write(&file, self.summary(&theirs)).unwrap();
            return;
        }
        let ours: Vec<u32> = self.cases.iter().map(|case| case.2).collect();
        let kept = std::fs::read_to_string(&file).unwrap_or_default();
        let ours = self.summary(&ours);
        if kept != ours {
            let differing: Vec<&str> =
                ours.lines().filter(|line| !kept.lines().any(|other| other == *line)).take(20).collect();
            panic!(
                "{} differs from what clang made, or the cases changed; run scripts/xlate-asm-table.sh.\n{}",
                file.display(),
                differing.join("\n")
            );
        }
    }

    /// One line for each form: its name, the number of cases and an FNV-1a hash of the words.
    fn summary(&self, words: &[u32]) -> String {
        let mut forms: Vec<(&str, u32, u64)> = Vec::new();
        let mut places = std::collections::HashMap::new();
        for ((form, _, _), word) in self.cases.iter().zip(words) {
            let at = *places.entry(form.as_str()).or_insert_with(|| {
                forms.push((form, 0, 0xcbf2_9ce4_8422_2325));
                forms.len() - 1
            });
            forms[at].1 += 1;
            for byte in word.to_le_bytes() {
                forms[at].2 = (forms[at].2 ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
            }
        }
        let mut text = String::new();
        for (form, count, hash) in forms {
            writeln!(text, "{form} {count} {hash:016x}").unwrap();
        }
        text
    }

    fn compare(&self, theirs: &[u32]) {
        assert_eq!(theirs.len(), self.cases.len(), "clang made another number of instructions");
        let wrong: Vec<String> = self
            .cases
            .iter()
            .zip(theirs)
            .filter(|((_, _, ours), theirs)| ours != *theirs)
            .map(|((_, text, ours), theirs)| format!("{text}: ours {ours:08x}, clang's {theirs:08x}"))
            .collect();
        assert!(wrong.is_empty(), "{} differ, among them:\n{}", wrong.len(), wrong[..wrong.len().min(30)].join("\n"));
    }

    fn assemble(&self, what: &str, lines: impl Iterator<Item = String>) -> (bool, String, PathBuf) {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        let source = dir.join(format!("{}-{what}.s", self.name));
        let object = source.with_extension("o");
        let text: String = lines.map(|line| line + "\n").collect();
        std::fs::write(&source, text).unwrap();
        let run = Command::new("xcrun")
            .args(["clang", "--target=aarch64-none-elf", "-march=armv8.7-a+crypto+fp16+rcpc+dotprod+rdm+crc"])
            .args(["-c", "-o"])
            .arg(&object)
            .arg(&source)
            .output()
            .expect("xcrun clang");
        (run.status.success(), String::from_utf8_lossy(&run.stderr).into_owned(), object)
    }

    /// The words clang makes of the cases; also checks that it refuses every refused line.
    fn clang(&self) -> Vec<u32> {
        if !self.refused.is_empty() {
            let (_, errors, _) = self.assemble("refused", self.refused.iter().cloned());
            let file = format!("{}-refused.s:", self.name);
            let at: std::collections::HashSet<usize> = errors
                .lines()
                .filter(|line| line.contains(" error: "))
                .filter_map(|line| line.split_once(&file)?.1.split(':').next()?.parse().ok())
                .collect();
            let taken: Vec<&String> =
                self.refused.iter().enumerate().filter(|(i, _)| !at.contains(&(i + 1))).map(|x| x.1).collect();
            assert!(
                taken.is_empty(),
                "clang takes {} lines we refuse: {:#?}",
                taken.len(),
                &taken[..taken.len().min(30)]
            );
        }
        let (good, errors, object) = self.assemble("cases", self.cases.iter().map(|case| case.1.clone()));
        assert!(good, "clang: {}", errors.lines().take(30).collect::<Vec<_>>().join("\n"));
        text_section(&std::fs::read(object).unwrap())
    }
}

/// The words of `.text` in a 64-bit little-endian ELF object.
fn text_section(elf: &[u8]) -> Vec<u32> {
    let number = |at: usize, bytes: usize| elf[at..at + bytes].iter().rev().fold(0u64, |n, &b| n << 8 | u64::from(b));
    let headers = number(0x28, 8) as usize;
    let (size, count, names) = (number(0x3a, 2) as usize, number(0x3c, 2) as usize, number(0x3e, 2) as usize);
    let strings = number(headers + names * size + 0x18, 8) as usize;
    for section in 0..count {
        let header = headers + section * size;
        let name = strings + number(header, 4) as usize;
        if elf[name..].starts_with(b".text\0") {
            let start = number(header + 0x18, 8) as usize;
            let length = number(header + 0x20, 8) as usize;
            return elf[start..start + length].chunks(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect();
        }
    }
    panic!("no .text");
}

/// The register numbers to try in an instruction with `fields` register fields: every number in every
/// field with the others held apart, and the ends in all of them at once.
pub fn sweep<const N: usize>() -> Vec<[u8; N]> {
    let held: [u8; N] = std::array::from_fn(|i| i as u8 + 1);
    let mut all = vec![[0; N], [30; N], [31; N]];
    for field in 0..N {
        for number in 0..32 {
            let mut one = held;
            one[field] = number;
            all.push(one);
        }
    }
    all
}

/// A register that is none when the number is 31.
pub fn gp(number: u8) -> Option<Reg> {
    Reg::new(number)
}

/// The name of a general register where 31 is the zero register.
pub fn zr_name(size: Size, number: u8) -> String {
    let letter = if size == Size::X { 'x' } else { 'w' };
    if number == 31 {
        format!("{letter}zr")
    } else {
        format!("{letter}{number}")
    }
}

/// The same where 31 is the stack pointer.
pub fn sp_name(size: Size, number: u8) -> String {
    match (number, size) {
        (31, Size::X) => "sp".into(),
        (31, Size::W) => "wsp".into(),
        _ => zr_name(size, number),
    }
}

/// The name of a base register.
pub fn base(number: u8) -> String {
    sp_name(Size::X, number)
}

pub fn base_reg(number: u8) -> Base {
    sp!(number, r => r.into())
}

pub fn v(number: u8) -> VReg {
    VReg::new(number).unwrap()
}

pub fn lower(value: impl std::fmt::Debug) -> String {
    format!("{value:?}").to_lowercase()
}

/// Runs `$body` with `$r` standing for the register of this number or for the zero register.
macro_rules! zr {
    ($number:expr, $r:ident => $body:expr) => {
        match $crate::gp($number) {
            Some($r) => $body,
            None => {
                let $r = notvm_xlate::arm64::asm::ZR;
                $body
            }
        }
    };
}

/// The same with the stack pointer in the place of the zero register.
macro_rules! sp {
    ($number:expr, $r:ident => $body:expr) => {
        match $crate::gp($number) {
            Some($r) => $body,
            None => {
                let $r = notvm_xlate::arm64::asm::SP;
                $body
            }
        }
    };
}

pub(crate) use {sp, zr};
