//! From a block of decoded x86 instructions to arm64 code.

use alloc::vec::Vec;

use notvm_x86::{Insn, Mode};

use crate::arm64::emit;
use crate::ir::Site;
use crate::x86;

/// Instructions that follow each other in memory, up to the first that may go somewhere else.
#[derive(Clone, Copy, Debug)]
pub struct Block<'a> {
    /// RIP of the first.
    pub start: u64,
    pub mode: Mode,
    pub insns: &'a [Insn],
}

/// How the code keeps x86's memory order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// The processor runs in Apple's TSO mode: plain loads and stores. This is what notvm will use.
    Tso,
    /// It does not: `LDAPR` and `STLR`, which fault where an access crosses 16 bytes.
    Acquire,
}

/// How the code reaches the guest's memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Through {
    /// A guest's address is the processor's own, as in the VM the plan is about.
    Address,
    /// A guest's address is looked up in the rows of [`Context::rows`](crate::Context) before every access,
    /// and what has no answer there calls [`Context::miss`](crate::Context). For running on the Mac itself.
    ///
    /// Such code is entered through [`glue`](crate::glue()) and goes back through
    /// [`Context::leave`](crate::Context), not with a `RET`: x29 and x30 are its own.
    Rows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub order: Order,
    pub through: Through,
    /// The block does not end at a conditional jump, which is a way out of its middle. It counts its
    /// instructions off [`Context::left`](crate::Context) and looks at the signals at its start, is entered and left with a jump and not a call, and names in [`Code::links`] where it can
    /// be made to go straight on. x30 is then its own to use. It goes out by a jump to
    /// [`Context::leave`](crate::Context), so it too is entered through [`glue`](crate::glue()), and
    /// [`Context::jumps`](crate::Context), [`rows`](crate::Context), [`signals`](crate::Context),
    /// [`leave`](crate::Context) and [`settle`](crate::Context) must be set.
    pub linked: bool,
    /// The guest may use SSE as it is now: CR0 has neither EM nor TS, CR4 has OSFXSR. Without it no
    /// instruction on an XMM register is translated.
    pub sse: bool,
    /// Every flag is written out after every instruction: only for measuring what dropping flags saves.
    pub keep_flags: bool,
}

impl Options {
    /// Not linked, addresses as they are, SSE on, flags dropped where nobody looks.
    pub fn new(order: Order) -> Options {
        Options { order, through: Through::Address, linked: false, sse: true, keep_flags: false }
    }
}

/// Where a linked block goes on at an address known when it was translated. Until somebody changes it, the
/// word leads to code that leaves with [`Context::link`](crate::Context) set to the word's own address; a
/// `B` to the block at `to` may be written over it, and the first word put back when that block goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    /// The word's number in [`Code::words`].
    pub word: u32,
    /// The RIP it stands for.
    pub to: u64,
}

/// Translated code.
///
/// A linked block writes `rip` only when it leaves. It goes straight only to addresses in the page of its own
/// start: whoever links must undo the links into a block when its page is written or no longer there.
///
/// A near CALL, JMP or RET whose target turns out not to be canonical is not done: see
/// [`Context::refused`](crate::Context::refused). One with such a target in the instruction itself
/// ends the block before it.
///
/// It is entered through [`Glue::enter`](crate::Glue) and no other way: besides x28 pointing at a
/// [`Context`](crate::Context) and the guest's registers in x0 to x15 and v0 to v15, it needs the flags and
/// the budget packed in x19 and the rows' address in x29. When `enter` returns, the registers and the new RIP
/// are in the context, and [`Context::rflags`](crate::Context::rflags) gives RFLAGS: the field
/// [`flags`](crate::Context) alone does not have the status flags. After a miss they come from
/// [`FlagState::rebuild`](crate::FlagState::rebuild) with the [`Site`]'s places. The code uses x16, x17, x19
/// to x27 and v16 to v31, keeps the stack pointer, and never touches x18.
///
/// Unless it is linked or [`Through::Rows`], it keeps x30 and ends with a `RET` to the glue. Else x30 is its
/// own and it leaves with a jump to [`Context::leave`](crate::Context), which must be
/// [`Glue::leave`](crate::Glue) of the glue that entered it. With [`Through::Rows`],
/// [`Context::miss`](crate::Context) and [`Context::rows`](crate::Context) must be set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Code {
    /// Runs anywhere: nothing in it depends on its own address.
    pub words: Vec<u32>,
    /// How many of the block's instructions it does, from the first. The interpreter does the next one.
    pub done: usize,
    /// The words that may fault, in order.
    pub faults: Vec<Site>,
    /// Empty unless [`Options::linked`].
    pub links: Vec<Link>,
}

/// The code and sites of one vector load and store and nothing else, for tests of the lookup.
#[doc(hidden)]
pub fn probe_vector(bytes: u8, order: Order, through: Through) -> Option<(Vec<u32>, Vec<Site>)> {
    emit::vector_probe(bytes, order, through).ok()
}

/// Translate as much of the block as can be, from its first instruction.
pub fn translate(block: &Block, order: Order) -> Code {
    translate_with(block, order, false)
}

/// The same, choosing whether every flag is written out after every instruction. That is only for
/// measuring what dropping flags saves.
pub fn translate_with(block: &Block, order: Order, keep_flags: bool) -> Code {
    translate_for(block, &Options { keep_flags, ..Options::new(order) })
}

/// Translate for whoever runs the code in the way `options` say.
pub fn translate_for(block: &Block, options: &Options) -> Code {
    if block.mode != Mode::Long64 {
        return Code::default();
    }
    let mut effects = Vec::with_capacity(block.insns.len());
    for insn in block.insns {
        let Some(effect) = x86::effect(insn, options) else { break };
        effects.push(effect);
        if effect.ends {
            break;
        }
    }
    // An instruction the back end cannot encode after all ends the block before it.
    loop {
        if effects.is_empty() {
            return Code::default();
        }
        match emit::block(block, &effects, options) {
            Ok((words, faults, links)) => return Code { words, done: effects.len(), faults, links },
            Err(at) => effects.truncate(at),
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use notvm_x86::decode;

    use super::*;
    use crate::{FlagState, Kind, Left, Place, Recipe, Source};

    fn block(bytes: &[u8]) -> Vec<Insn> {
        let (mut at, mut all) = (0, Vec::new());
        while at < bytes.len() {
            let insn = decode(&bytes[at..], Mode::Long64).unwrap();
            at += usize::from(insn.len);
            all.push(insn);
        }
        all
    }

    fn code(bytes: &[u8], order: Order) -> Code {
        translate(&Block { start: 0x1000, mode: Mode::Long64, insns: &block(bytes) }, order)
    }

    #[test]
    fn the_fault_table_names_each_word_that_touches_memory() {
        // add rax, rbx; add [rcx], rax; push rdx; ret
        let code = code(&[0x48, 0x01, 0xd8, 0x48, 0x01, 0x01, 0x52, 0xc3], Order::Tso);
        assert_eq!(code.done, 4);
        let rows: Vec<(u32, u64)> = code.faults.iter().map(|s| (s.insn, s.rip)).collect();
        // The sum is loaded and stored, then PUSH stores and RET loads.
        assert_eq!(rows, [(1, 0x1003), (1, 0x1003), (2, 0x1006), (3, 0x1007)]);
        assert!(code.faults.windows(2).all(|w| w[0].word < w[1].word));
        // LDR or STR of an X register, at each.
        for site in &code.faults {
            assert_eq!(code.words[site.word as usize] >> 30, 3);
        }
        // Before the first ADD to memory, the flags are the first ADD's, to be told from its sum and what was
        // added, so that nothing was spent on them.
        let sum = Recipe { kind: Kind::Added, bytes: 8, x: Source::Guest(0), y: Source::Guest(3) };
        let flags = FlagState([Place::From(sum); 6]);
        assert_eq!(code.faults[0].flags, flags);
        assert_eq!(code.faults[1].flags, flags);
        assert_eq!(code.words[0], 0x8b03_0000);
    }

    #[test]
    fn the_flags_are_rebuilt_from_where_the_row_says() {
        let low = Place::From(Recipe { kind: Kind::Carried, bytes: 8, x: Source::First, y: Source::Second });
        let state = FlagState([Place::NzcvInverted, low, low, Place::Nzcv, Place::Zero, Place::Saved]);
        let left =
            Left { flags: 0x202, status: 1 << 11 | 1 << 7, nzcv: 1 << 30, first: 3, second: 0x10, gpr: &[0; 16] };
        // C clear, Z set; the result 3 has two ones; bit 4 differs from the operands'.
        assert_eq!(state.rebuild(&left), 0x202 | 1 << 11 | 0x55);
        // 3 - 0x10 of 8 bytes, remembered by the block before: CF, PF and SF.
        let before = FlagState([Place::Before; 6]);
        assert_eq!(before.rebuild(&Left { status: 0x800b, ..left }), 0x202 | 0x85);
        assert_eq!(before.rebuild(&Left { status: 0x40, ..left }), 0x242);
    }

    #[test]
    fn flags_are_worked_out_as_the_instruction_would_leave_them() {
        let of = |kind, bytes, x: u64, y: i32| {
            Recipe { kind, bytes, x: Source::First, y: Source::Number(y) }.flags(x, y as u64)
        };
        // 0xff + 1 in a byte: CF, PF, AF and ZF; and the same from the sum.
        assert_eq!(of(Kind::Add, 1, 0x12ff, 1), 0x55);
        assert_eq!(of(Kind::Added, 1, 0x1200, 1), 0x55);
        // 0 - 1: CF, PF, AF and SF.
        assert_eq!(of(Kind::Sub, 4, 0, 1), 0x95);
        assert_eq!(of(Kind::Subtracted, 4, 0xffff_ffff, 1), 0x95);
        assert_eq!(of(Kind::Negated, 4, 0xffff_ffff, 0), 0x95);
        // 0x80 shifted out of a byte: CF, PF, ZF and OF.
        assert_eq!(of(Kind::Shl, 1, 0x80, 1), 0x845);
        assert_eq!(of(Kind::MulSigned, 4, 0x7fff_ffff, 2), 0x801);
        assert_eq!(of(Kind::MulUnsigned, 4, 0x7fff_ffff, 2), 0);
    }

    #[test]
    fn what_is_not_translated_ends_the_block() {
        // mov eax, 1; cpuid; inc eax
        let bytes = [0xb8, 1, 0, 0, 0, 0x0f, 0xa2, 0xff, 0xc0];
        assert_eq!(code(&bytes, Order::Tso).done, 1);
        assert_eq!(code(&bytes[5..], Order::Tso), Code::default());
        // Nothing but 64-bit code yet.
        let insns = block(&bytes);
        let other = Block { start: 0, mode: Mode::Prot32, insns: &insns };
        assert_eq!(translate(&other, Order::Tso), Code::default());
    }

    #[test]
    fn a_target_in_the_instruction_that_is_not_canonical_ends_the_block_before_it() {
        // inc eax; then jmp, call or jz past the top of the lower half.
        for branch in [&[0xebu8, 0x10][..], &[0xe8, 0x10, 0, 0, 0], &[0x74, 0x10]] {
            let insns = block(&[&[0xff, 0xc0][..], branch].concat());
            let high = Block { start: 0x7fff_ffff_fff0, mode: Mode::Long64, insns: &insns };
            assert_eq!(translate(&high, Order::Tso).done, 1);
        }
    }

    #[test]
    fn each_order_gets_its_loads_stores_and_barriers() {
        // mov rax, [rcx]; mov [rdx], rax
        let plain = [0x48, 0x8b, 0x01, 0x48, 0x89, 0x02];
        let words = |bytes: &[u8], order| {
            let mut a = Vec::new();
            for word in code(bytes, order).words {
                a.push(word);
            }
            a
        };
        // LDAPR X and STLR X, whatever the registers.
        let ordered = |words: &[u32]| {
            let loads = words.iter().filter(|&&w| w & 0xffff_fc00 == 0xf8bf_c000).count();
            let stores = words.iter().filter(|&&w| w & 0xffff_fc00 == 0xc89f_fc00).count();
            (loads, stores)
        };
        assert_eq!(ordered(&words(&plain, Order::Tso)), (0, 0));
        assert_eq!(ordered(&words(&plain, Order::Acquire)), (1, 1));
        // DMB ISH for MFENCE and after LOCK ADD, in either order; an LSE add that acquires and releases.
        const DMB_ISH: u32 = 0xd503_3bbf;
        for order in [Order::Tso, Order::Acquire] {
            assert!(words(&[0x0f, 0xae, 0xf0], order).contains(&DMB_ISH));
            let add = words(&[0xf0, 0x48, 0x01, 0x01], order);
            assert!(add.contains(&DMB_ISH));
            assert!(add.iter().any(|w| w & 0xffe0_fc00 == 0xf8e0_0000));
        }
        // LOCK CMPXCHG, which may store nothing, has one before it too where stores are plain.
        for (order, before) in [(Order::Tso, true), (Order::Acquire, false)] {
            let cas = words(&[0xf0, 0x48, 0x0f, 0xb1, 0x11], order);
            let at = cas.iter().position(|w| w & 0xffe0_fc00 == 0xc8e0_fc00).unwrap();
            assert_eq!(cas[..at].contains(&DMB_ISH), before);
            assert!(cas[at..].contains(&DMB_ISH));
        }
    }

    #[test]
    fn without_sse_a_block_ends_before_the_first_xmm_instruction() {
        // inc eax; pxor xmm0, xmm0; inc eax
        let insns = block(&[0xff, 0xc0, 0x66, 0x0f, 0xef, 0xc0, 0xff, 0xc0]);
        let b = Block { start: 0x1000, mode: Mode::Long64, insns: &insns };
        for (sse, done) in [(true, 3), (false, 1)] {
            let options = Options { sse, ..Options::new(Order::Tso) };
            assert_eq!(translate_for(&b, &options).done, done);
        }
    }

    #[test]
    fn dropped_flags_cost_nothing() {
        // add rax, rbx; add rax, rbx
        let bytes = [0x48, 0x01, 0xd8, 0x48, 0x01, 0xd8];
        let insns = block(&bytes);
        let b = Block { start: 0, mode: Mode::Long64, insns: &insns };
        let (lazy, all) = (translate(&b, Order::Tso), translate_with(&b, Order::Tso, true));
        assert!(lazy.words.len() < all.words.len());
    }
}
