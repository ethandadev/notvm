use std::fmt;

/// Why a stream was refused. Every one of these ends the context: a guest that sends bytes we
/// cannot follow has lost its place, and nothing after them can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The stream ends inside a command.
    Truncated,
    /// A value that no correct encoder writes.
    Invalid(&'static str),
    /// Something Venus can say that this decoder does not read yet.
    Unsupported(&'static str),
    /// A command this decoder does not know, by its number.
    UnknownCommand(u32),
    /// A handle that does not exist, is of another kind or belongs to another object.
    Handle(u64),
    /// More of something than we take.
    Limit(&'static str),
    /// A range outside its shared memory, or memory that is not there.
    Memory,
    /// The context was already ended by an earlier error.
    Dead,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the stream ends inside a command"),
            Self::Invalid(what) => write!(f, "invalid {what}"),
            Self::Unsupported(what) => write!(f, "unsupported {what}"),
            Self::UnknownCommand(n) => write!(f, "unknown command {n}"),
            Self::Handle(id) => write!(f, "bad handle {id:#x}"),
            Self::Limit(what) => write!(f, "too much: {what}"),
            Self::Memory => f.write_str("outside shared memory"),
            Self::Dead => f.write_str("the context has failed"),
        }
    }
}

impl std::error::Error for Error {}
