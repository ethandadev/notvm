//! **A stub.** The translator itself is a task of milestone V0; only these types are fixed.

use crate::{Error, Layout};

/// The largest shader taken, in words: 4 MB.
pub const MAX_WORDS: usize = 1 << 20;
/// How deep types and control flow may nest.
pub const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    Vertex,
    Fragment,
    Compute,
}

#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    pub stage: Stage,
    /// The entry point's name in the SPIR-V.
    pub entry: &'a str,
    pub layout: &'a Layout,
    /// `SpecId` and the constant's 32 bits. A boolean is 0 or 1. Ids the shader lacks are ignored.
    pub specialization: &'a [(u32, u32)],
}

/// A translated shader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Msl {
    /// A whole source file. The same input always gives the same text: it is a key of the cache.
    pub source: String,
    /// The function's name in `source`. Never `main`, which Metal does not allow.
    pub entry: String,
    /// Bit `n` is set when the shader reads descriptor set `n`.
    pub sets: u32,
    /// Whether it reads push constants.
    pub push: bool,
    /// The size of a workgroup, for a compute shader; otherwise 1, 1, 1.
    pub workgroup: [u32; 3],
}

/// Translates one entry point.
///
/// The source follows [`crate::layout`]; [`crate::reference`] has the bench's shaders as they must
/// behave. In a vertex shader it negates the `y` of the position at the end, because Vulkan's clip
/// space points down and Metal's up; the driver leaves viewports and winding alone.
pub fn translate(words: &[u32], options: &Options<'_>) -> Result<Msl, Error> {
    if words.len() > MAX_WORDS {
        return Err(Error::Limit("words"));
    }
    let _ = options;
    Err(Error::Unsupported("everything: the translator is not written yet".into()))
}
