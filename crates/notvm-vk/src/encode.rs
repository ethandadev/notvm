//! Encoding: from a checked list to Metal's commands. **A stub:** it encodes an empty frame.

use std::any::Any;
use std::sync::Arc;

use notvm_mtl::{Frame, Gpu};

use crate::memory::Writer;
use crate::record::CommandList;
use crate::Result;

/// A list ready for the GPU, with everything that must live until the GPU is done.
pub struct Encoded<G: Gpu> {
    /// Ended.
    pub frame: G::Frame,
    /// Holds the memory of the draws' roots.
    pub uploads: Writer<G>,
    /// Pipelines, textures and memory the frame uses.
    pub keep: Vec<Arc<dyn Any + Send + Sync>>,
}

/// Encodes a list into a frame that the GPU does not use. The same list can be encoded again.
pub fn encode<G: Gpu>(_list: &CommandList<G>, mut frame: G::Frame, uploads: Writer<G>) -> Result<Encoded<G>> {
    frame.begin()?;
    frame.end()?;
    Ok(Encoded { frame, uploads, keep: Vec::new() })
}
