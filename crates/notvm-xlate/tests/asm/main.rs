//! Every form of the assembler against clang's.
//!
//! Each test writes instructions two ways: by calling the assembler, and as the text clang's assembler
//! takes. The committed tables (`*.tbl`) hold, for every form, how many cases there are and a hash of
//! clang's bytes for them; `cargo test` compares ours with those and needs no clang.
//! `scripts/xlate-asm-table.sh` makes the tables again: it assembles the text with clang, compares word by
//! word, and checks that clang refuses what we refuse.

mod table;

mod atomic;
mod bits;
mod branch;
mod constant;
mod flags;
mod fp;
mod int;
mod lane;
mod mem;
mod pair;
mod simd;
mod simd_mem;
mod system;

pub use table::*;
