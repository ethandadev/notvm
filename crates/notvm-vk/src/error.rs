use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

/// Why the core refused, in terms that a front end can turn into a `VkResult`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// `VK_ERROR_OUT_OF_DEVICE_MEMORY`.
    OutOfMemory,
    /// `VK_ERROR_OUT_OF_POOL_MEMORY`.
    OutOfPool,
    /// `VK_ERROR_DEVICE_LOST`, and why. Final.
    Lost(String),
    /// An id of an object that is gone or never was.
    Stale,
    /// A range outside its object.
    Range,
    /// Something Vulkan does not allow.
    Invalid(&'static str),
    /// Something Vulkan allows and we did not offer.
    Unsupported(&'static str),
    /// A shader that we, or Metal's compiler, refused.
    Shader(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfMemory => f.write_str("out of memory"),
            Self::OutOfPool => f.write_str("the descriptor pool is used up"),
            Self::Lost(why) => write!(f, "the device is lost: {why}"),
            Self::Stale => f.write_str("no such object"),
            Self::Range => f.write_str("outside the object"),
            Self::Invalid(what) => write!(f, "invalid {what}"),
            Self::Unsupported(what) => write!(f, "unsupported {what}"),
            Self::Shader(why) => write!(f, "refused shader: {why}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<notvm_mtl::Error> for Error {
    fn from(error: notvm_mtl::Error) -> Self {
        use notvm_mtl::Error as E;
        match error {
            E::NoDevice => Self::Unsupported("GPU"),
            E::OutOfMemory => Self::OutOfMemory,
            E::Compile(why) => Self::Shader(why),
            E::Lost(why) => Self::Lost(why),
            E::Invalid(what) => Self::Invalid(what),
            E::Unsupported(what) => Self::Unsupported(what),
        }
    }
}

impl From<notvm_msl::Error> for Error {
    fn from(error: notvm_msl::Error) -> Self {
        Self::Shader(error.to_string())
    }
}
