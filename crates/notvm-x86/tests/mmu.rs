//! Paging and segment limits, from the rules in Intel's manual (volume 3, chapters 4 and 5).

use notvm_x86::mmu::check_segment;
use notvm_x86::state::{DS, SS};
use notvm_x86::{Cpu, Fault, Mode, Segment};

#[test]
fn segment_limits() {
    let segment = |limit, big, expand_down| Segment { limit, big, expand_down, ..Segment::default() };
    // Limit, D/B, expand-down, offset, size, allowed.
    let cases = [
        (0xff, false, false, 0xff, 1, true),
        (0xff, false, false, 0xfc, 4, true),
        (0xff, false, false, 0xfd, 4, false),
        (0xff, false, false, 0x100, 1, false),
        (0, false, false, 0, 1, true),
        (u32::MAX, true, false, 0xffff_fffe, 4, true),
        (0xffff_fffe, true, false, 0xffff_fffe, 2, false),
        (0xff, false, true, 0xff, 1, false),
        (0xff, false, true, 0x100, 1, true),
        (0xff, false, true, 0xfffc, 4, true),
        (0xff, false, true, 0xfffd, 4, false),
        (0xff, false, true, 0x1_0000, 1, false),
        (0xff, true, true, 0x1_0000, 1, true),
        (0xff, true, true, 0xffff_fffc, 4, true),
        (0xff, true, true, 0xffff_fffd, 4, false),
        (u32::MAX, true, true, 0, 1, false),
    ];
    let mut cpu = Cpu::prot32();
    for (limit, big, down, offset, size, allowed) in cases {
        for (n, fault) in [(DS, Fault::Gp(0)), (SS, Fault::Ss(0))] {
            cpu.seg[n] = segment(limit, big, down);
            let expected = if allowed { Ok(()) } else { Err(fault) };
            let got = check_segment(&cpu, Mode::Prot32, n as u8, offset, size);
            assert_eq!(got, expected, "{limit:#x} {big} {down} {offset:#x} {size}");
        }
    }
    // 64-bit code has no limits, only canonical addresses, and FS's base counts towards that.
    let mut cpu = Cpu::long64();
    cpu.seg[DS].limit = 0;
    assert_eq!(check_segment(&cpu, Mode::Long64, DS as u8, 0x1234, 8), Ok(()));
    assert_eq!(check_segment(&cpu, Mode::Long64, DS as u8, 1 << 47, 1), Err(Fault::Gp(0)));
    assert_eq!(check_segment(&cpu, Mode::Long64, SS as u8, (1 << 47) - 1, 2), Err(Fault::Ss(0)));
    cpu.seg[4].base = 0xffff_8000_0000_0000;
    assert_eq!(check_segment(&cpu, Mode::Long64, 4, 0, 8), Ok(()));
    assert_eq!(check_segment(&cpu, Mode::Long64, 4, u64::MAX, 1), Err(Fault::Gp(0)));
}
