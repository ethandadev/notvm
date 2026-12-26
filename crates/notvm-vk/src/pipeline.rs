//! Shaders and graphics pipelines. **A stub:** milestone V0 translates and compiles here.

use std::sync::Arc;

use notvm_msl::Layout;
use notvm_mtl::Gpu;

use crate::objects::Objects;
use crate::{PipelineDesc, Result};

/// `VkShaderModule`: SPIR-V as it came. It is only looked at when a pipeline is made of it.
pub struct Shader {
    pub words: Arc<[u32]>,
}

/// A graphics pipeline.
pub struct Pipeline<G: Gpu> {
    layout: Arc<Layout>,
    /// What Metal made of it.
    #[expect(dead_code, reason = "the stub makes none")]
    metal: Option<Arc<G::Pipeline>>,
}

impl<G: Gpu> Pipeline<G> {
    pub fn layout(&self) -> &Layout {
        &self.layout
    }
}

/// The pipelines of a device. Two threads that ask for the same one get one, and compile once.
pub struct Pipelines<G: Gpu> {
    #[expect(dead_code, reason = "the stub compiles nothing")]
    gpu: Arc<G>,
}

impl<G: Gpu> Pipelines<G> {
    pub fn new(gpu: Arc<G>) -> Self {
        Self { gpu }
    }

    /// Resolves what `desc` names. Cheap: the caller holds the lock of the objects.
    pub fn prepare(&self, objects: &Objects<G>, desc: &PipelineDesc<G>) -> Result<Prepared> {
        objects.shaders.get(desc.vertex.shader)?;
        if let Some(fragment) = &desc.fragment {
            objects.shaders.get(fragment.shader)?;
        }
        Ok(Prepared { layout: objects.pipeline_layouts.get(desc.layout)?.layout.clone() })
    }

    /// Translates and compiles, which takes long. The caller holds no lock.
    pub fn build(&self, prepared: Prepared) -> Result<Pipeline<G>> {
        Ok(Pipeline { layout: prepared.layout, metal: None })
    }
}

/// A checked description that needs no object any more.
pub struct Prepared {
    layout: Arc<Layout>,
}
