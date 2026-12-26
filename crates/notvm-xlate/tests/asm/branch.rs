//! Branches, addresses and labels.

use notvm_xlate::arm64::asm::*;

use crate::*;

/// Offsets for a field reaching `bits` bits of words: both ends and around zero.
fn offsets(bits: u32) -> [i64; 6] {
    let reach = 4i64 << (bits - 1);
    [0, 4, -4, 0x400, reach - 4, -reach]
}

fn too_far(bits: u32) -> [i64; 3] {
    let reach = 4i64 << (bits - 1);
    [reach, -reach - 4, 2]
}

#[test]
fn branches() {
    let mut t = Table::new("branch");
    for offset in offsets(26) {
        t.case("b", format!("b #{offset}"), |a| a.b(Target::Rel(offset)));
        t.case("bl", format!("bl #{offset}"), |a| a.bl(Target::Rel(offset)));
        assert_eq!(branch_word(false, offset).unwrap(), {
            let mut a = Asm::new();
            a.b(Target::Rel(offset)).unwrap();
            a.words()[0]
        });
    }
    for offset in too_far(26) {
        t.refuse(format!("b #{offset}"), |a| a.b(Target::Rel(offset)));
        t.refuse(format!("bl #{offset}"), |a| a.bl(Target::Rel(offset)));
    }
    for offset in offsets(19) {
        for &cond in Cond::ALL {
            let c = lower(cond);
            t.case("b.cond", format!("b.{c} #{offset}"), |a| a.b_cond(cond, Target::Rel(offset)));
        }
    }
    for offset in too_far(19) {
        t.refuse(format!("b.eq #{offset}"), |a| a.b_cond(Cond::Eq, Target::Rel(offset)));
    }
    for (name, not) in [("cbz", false), ("cbnz", true)] {
        for size in [Size::W, Size::X] {
            let write = |a: &mut Asm, r: u8, offset: i64| {
                let to = Target::Rel(offset);
                zr!(r, r => if not { a.cbnz(size, r, to) } else { a.cbz(size, r, to) })
            };
            let text = |r, offset: i64| format!("{name} {}, #{offset}", zr_name(size, r));
            let form = format!("{name}.{size:?}");
            for r in 0..32 {
                t.case(&form, text(r, 8), |a| write(a, r, 8));
            }
            for offset in offsets(19) {
                t.case(&form, text(1, offset), |a| write(a, 1, offset));
            }
            for offset in too_far(19) {
                t.refuse(text(1, offset), |a| write(a, 1, offset));
            }
        }
    }
    for (name, not) in [("tbz", false), ("tbnz", true)] {
        let write = |a: &mut Asm, r: u8, bit, offset: i64| {
            let to = Target::Rel(offset);
            zr!(r, r => if not { a.tbnz(r, bit, to) } else { a.tbz(r, bit, to) })
        };
        let text = |r, bit: u32, offset: i64| {
            let size = if bit < 32 { Size::W } else { Size::X };
            format!("{name} {}, #{bit}, #{offset}", zr_name(size, r))
        };
        for r in 0..32 {
            t.case(name, text(r, 5, 8), |a| write(a, r, 5, 8));
        }
        for bit in 0..64 {
            t.case(name, text(1, bit, -8), |a| write(a, 1, bit, -8));
        }
        for offset in offsets(14) {
            t.case(name, text(1, 63, offset), |a| write(a, 1, 63, offset));
        }
        for offset in too_far(14) {
            t.refuse(text(1, 0, offset), |a| write(a, 1, 0, offset));
        }
        t.refuse(text(1, 64, 0), |a| write(a, 1, 64, 0));
    }
    for r in 0..32 {
        let x = zr_name(Size::X, r);
        for name in ["br", "blr", "ret"] {
            t.case(name, format!("{name} {x}"), |a| {
                zr!(r, r => match name {
                    "br" => a.br(r),
                    "blr" => a.blr(r),
                    _ => a.ret(r),
                });
                Ok(())
            });
        }
        t.case("adr", format!("adr {x}, #12"), |a| zr!(r, r => a.adr(r, Target::Rel(12))));
        t.case("adrp", format!("adrp {x}, #8192"), |a| zr!(r, r => a.adrp(r, 2)));
    }
    let far = 1i64 << 20;
    for offset in [0, 1, 2, 3, -1, -4, far - 1, -far] {
        t.case("adr", format!("adr x1, #{offset}"), |a| a.adr(X1, Target::Rel(offset)));
    }
    for offset in [far, -far - 1] {
        t.refuse(format!("adr x1, #{offset}"), |a| a.adr(X1, Target::Rel(offset)));
    }
    for pages in [0, 1, -1, far - 1, -far] {
        t.case("adrp", format!("adrp x1, #{}", pages * 4096), |a| a.adrp(X1, pages));
    }
    for pages in [far, -far - 1] {
        t.refuse(format!("adrp x1, #{}", pages * 4096), |a| a.adrp(X1, pages));
    }
    t.finish();
}

/// Writes through labels and through offsets must give the same words.
#[test]
fn labels() {
    let mut a = Asm::new();
    let start = a.label();
    let end = a.label();
    a.bind(start).unwrap();
    a.b(end).unwrap();
    a.cbz(Size::X, X1, end).unwrap();
    a.tbnz(X2, 40, start).unwrap();
    a.adr(X3, end).unwrap();
    a.cbnz(Size::W, X4, end).unwrap();
    a.b_cond(Cond::Ne, start).unwrap();
    a.bl(start).unwrap();
    a.bind(end).unwrap();
    assert_eq!(a.bind(end), Err(Error::Label));
    assert_eq!(a.here(), 28);

    let mut b = Asm::new();
    b.b(Target::Rel(28)).unwrap();
    b.cbz(Size::X, X1, Target::Rel(24)).unwrap();
    b.tbnz(X2, 40, Target::Rel(-8)).unwrap();
    b.adr(X3, Target::Rel(16)).unwrap();
    b.cbnz(Size::W, X4, Target::Rel(12)).unwrap();
    b.b_cond(Cond::Ne, Target::Rel(-20)).unwrap();
    b.bl(Target::Rel(-24)).unwrap();
    assert_eq!(a.finish().unwrap(), b.finish().unwrap());
}

#[test]
fn labels_that_cannot_be_joined() {
    let mut a = Asm::new();
    let never = a.label();
    a.b(never).unwrap();
    assert_eq!(a.finish(), Err(Error::Label));

    // A label of another assembler, with a number this one has not given out. One with a number
    // it has would not be told apart.
    let mut other = Asm::new();
    other.label();
    let strange = other.label();
    let mut a = Asm::new();
    assert_eq!(a.b(strange), Err(Error::Label));
    assert_eq!(a.bind(strange), Err(Error::Label));
    assert!(a.words().is_empty());

    let mut a = Asm::new();
    let far = a.label();
    a.tbz(X0, 0, far).unwrap();
    for _ in 0..(32 * 1024 / 4) {
        // NOP
        a.word(0xd503_201f);
    }
    a.bind(far).unwrap();
    assert_eq!(a.finish(), Err(Error::Range));
}
