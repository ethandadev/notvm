//! The command line: what notvm is asked to do, and the text that says what it can be asked.

mod usage;

#[cfg(test)]
pub(crate) use usage::USAGE;
pub(crate) use usage::{help_for, refuse, usage};
