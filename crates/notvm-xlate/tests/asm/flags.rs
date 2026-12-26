//! The instructions on NZCV.

use notvm_xlate::arm64::asm::*;

use crate::*;

#[test]
fn flags() {
    let mut t = Table::new("flags");
    type Plain = (&'static str, fn(&mut Asm));
    let plain: [Plain; 3] = [("cfinv", Asm::cfinv), ("axflag", Asm::axflag), ("xaflag", Asm::xaflag)];
    for (name, write) in plain {
        t.case(name, name.into(), |a| {
            write(a);
            Ok(())
        });
    }
    for r in 0..32 {
        let x = zr_name(Size::X, r);
        let w = zr_name(Size::W, r);
        t.case("rmif", format!("rmif {x}, #5, #9"), |a| zr!(r, r => a.rmif(r, 5, 9)));
        for (name, half) in [("setf8", false), ("setf16", true)] {
            t.case(name, format!("{name} {w}"), |a| {
                zr!(r, r => if half { a.setf16(r) } else { a.setf8(r) });
                Ok(())
            });
        }
    }
    for rotate in 0..64 {
        for mask in 0..16 {
            t.case("rmif", format!("rmif x1, #{rotate}, #{mask}"), |a| a.rmif(X1, rotate, mask));
        }
    }
    t.refuse("rmif x1, #64, #0".into(), |a| a.rmif(X1, 64, 0));
    t.refuse("rmif x1, #0, #16".into(), |a| a.rmif(X1, 0, 16));
    t.finish();
}
