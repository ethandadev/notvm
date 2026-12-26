use std::fmt;

/// Why a shader was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// More than we take of something.
    Limit(&'static str),
    /// Not SPIR-V, or SPIR-V that breaks its own rules, at this word.
    Malformed { word: usize, what: &'static str },
    /// Correct SPIR-V that is not translated yet: the name of the opcode, capability or built-in.
    Unsupported(String),
    /// No entry point of this name and stage.
    NoEntry,
    /// The shader uses a descriptor that its pipeline layout does not have, or has as another kind.
    Descriptor { set: u32, binding: u32 },
    /// Set or push constant layouts that contradict themselves.
    Layout(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit(what) => write!(f, "too much: {what}"),
            Self::Malformed { word, what } => write!(f, "malformed SPIR-V at word {word}: {what}"),
            Self::Unsupported(what) => write!(f, "unsupported SPIR-V: {what}"),
            Self::NoEntry => f.write_str("no such entry point"),
            Self::Descriptor { set, binding } => write!(f, "descriptor {set}.{binding} is not in the layout"),
            Self::Layout(what) => write!(f, "bad layout: {what}"),
        }
    }
}

impl std::error::Error for Error {}
