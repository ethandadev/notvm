//! System registers, barriers, hints and exceptions.

use notvm_xlate::arm64::asm::*;

use crate::*;

#[test]
fn system_registers() {
    let mut t = Table::new("sysreg");
    for &(name, register) in SysReg::NAMED {
        for r in [0, 17, 31] {
            let x = zr_name(Size::X, r);
            let read = |a: &mut Asm| zr!(r, r => a.mrs(r, register));
            let write = |a: &mut Asm| zr!(r, r => a.msr(register, r));
            // What the register does not allow, clang refuses by name too.
            if read(&mut Asm::new()).is_ok() {
                t.case("mrs", format!("mrs {x}, {name}"), read);
            } else {
                t.refuse(format!("mrs {x}, {name}"), read);
            }
            if write(&mut Asm::new()).is_ok() {
                t.case("msr", format!("msr {name}, {x}"), write);
            } else {
                t.refuse(format!("msr {name}, {x}"), write);
            }
        }
    }
    // Every number in every field, by the generic name.
    let held = [3, 3, 4, 2, 1];
    let limits = [(2, 4), (0, 8), (0, 16), (0, 16), (0, 8)];
    let mut every = vec![held];
    for (field, (from, to)) in limits.into_iter().enumerate() {
        for number in from..to {
            let mut one = held;
            one[field] = number;
            every.push(one);
        }
    }
    for [op0, op1, crn, crm, op2] in every {
        let register = SysReg::new(op0, op1, crn, crm, op2).unwrap();
        let name = format!("s{op0}_{op1}_c{crn}_c{crm}_{op2}");
        t.case("mrs.generic", format!("mrs x3, {name}"), |a| a.mrs(X3, register));
        t.case("msr.generic", format!("msr {name}, x3"), |a| a.msr(register, X3));
    }
    for r in 0..32 {
        let x = zr_name(Size::X, r);
        t.case("mrs", format!("mrs {x}, fpcr"), |a| zr!(r, r => a.mrs(r, SysReg::FPCR)));
        t.case("msr", format!("msr nzcv, {x}"), |a| zr!(r, r => a.msr(SysReg::NZCV, r)));
    }
    for numbers in [[1, 0, 0, 0, 0], [4, 0, 0, 0, 0], [3, 8, 0, 0, 0], [3, 0, 16, 0, 0], [3, 0, 0, 16, 0]] {
        let [a, b, c, d, e] = numbers;
        assert_eq!(SysReg::new(a, b, c, d, e), None);
    }
    assert_eq!(SysReg::new(3, 0, 0, 0, 8), None);

    for &field in Pstate::ALL {
        let name = lower(field);
        let limit = if name.starts_with("daif") { 16 } else { 2 };
        for value in 0..limit {
            t.case(&name, format!("msr {name}, #{value}"), |a| a.msr_imm(field, value));
        }
        t.refuse_ours(&format!("msr {name}, #{limit}"), |a| a.msr_imm(field, limit));
    }
    t.finish();
}

#[test]
fn system_instructions() {
    let mut t = Table::new("system");
    for &op in Maintenance::ALL {
        // "TlbiVae1is" is `tlbi vae1is`.
        let name = lower(op);
        let (kind, what) = name.split_at(if name.starts_with("tlbi") { 4 } else { 2 });
        let takes = zr!(1, r => Asm::new().maintain(op, r)).is_ok() && !matches!(what, "vmalle1" | "vmalle1is");
        let takes = takes && !matches!(op, Maintenance::IcIalluis | Maintenance::IcIallu);
        if takes {
            for r in 0..32 {
                let text = format!("{kind} {what}, {}", zr_name(Size::X, r));
                t.case(&name, text, |a| zr!(r, r => a.maintain(op, r)));
            }
        } else {
            t.case(&name, format!("{kind} {what}"), |a| a.maintain(op, ZR));
            t.refuse(format!("{kind} {what}, x1"), |a| a.maintain(op, X1));
        }
    }
    for &reach in Barrier::ALL {
        let name = lower(reach);
        t.case("dmb", format!("dmb {name}"), |a| {
            a.dmb(reach);
            Ok(())
        });
        t.case("dsb", format!("dsb {name}"), |a| {
            a.dsb(reach);
            Ok(())
        });
    }
    type Plain = (&'static str, fn(&mut Asm));
    let plain: [Plain; 5] =
        [("isb", Asm::isb), ("sb", Asm::sb), ("clrex", Asm::clrex), ("nop", Asm::nop), ("eret", Asm::eret)];
    for (name, write) in plain {
        t.case(name, name.into(), |a| {
            write(a);
            Ok(())
        });
    }
    for &hint in Hint::ALL {
        t.case("hint", lower(hint), |a| {
            a.hint(hint);
            Ok(())
        });
    }
    for number in [0, 1, 0x1234, 0xffff] {
        for &trap in Trap::ALL {
            let name = lower(trap);
            t.case(&name, format!("{name} #{number}"), |a| a.trap(trap, number));
        }
        t.case("udf", format!("udf #{number}"), |a| a.udf(number));
    }
    for &trap in Trap::ALL {
        t.refuse(format!("{} #65536", lower(trap)), |a| a.trap(trap, 0x10000));
    }
    t.refuse("udf #65536".into(), |a| a.udf(0x10000));
    t.finish();
}
