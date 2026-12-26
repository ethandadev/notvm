//! Shaders and graphics pipelines. [`Pipelines::prepare`] checks a description under the lock of the
//! objects; [`Pipelines::build`] translates and compiles with no lock held.
//!
//! What Metal makes is kept in a bounded cache, keyed by everything that goes into it. Two threads
//! that ask for the same one get one, and compile once.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use notvm_msl::layout::vertex_buffer_index;
use notvm_msl::{Layout, Msl, Options, Stage};
use notvm_mtl::api::{self, Function, PixelFormat};
use notvm_mtl::Gpu;

use crate::objects::Objects;
use crate::{caps, lock, Cull, Error, PipelineDesc, Rect, Result, StageDesc, Topology, Viewport};

/// The most pipelines the cache holds, and the most words of SPIR-V in its keys.
const CACHE_PIPELINES: usize = 1024;
const CACHE_WORDS: usize = 1 << 23;
/// The most specialization constants of one stage, and bytes of an entry's name.
const MAX_SPECIALIZATION: usize = 1024;
const MAX_ENTRY: usize = 256;

/// `VkShaderModule`: SPIR-V as it came. It is only looked at when a pipeline is made of it.
pub struct Shader {
    pub words: Arc<[u32]>,
}

/// What turns SPIR-V into Metal source: [`notvm_msl::translate`].
pub type Translator = fn(&[u32], &Options<'_>) -> std::result::Result<Msl, notvm_msl::Error>;

/// A graphics pipeline.
pub struct Pipeline<G: Gpu> {
    state: Arc<State<G>>,
}

/// What a recorded command buffer keeps of a pipeline.
pub(crate) struct State<G: Gpu> {
    pub layout: Arc<Layout>,
    pub metal: Arc<G::Pipeline>,
    pub topology: Topology,
    pub cull: Cull,
    pub front_counter_clockwise: bool,
    pub viewport: Option<Viewport>,
    pub scissor: Option<Rect>,
    pub colors: Vec<PixelFormat>,
    pub depth: Option<PixelFormat>,
    /// There whenever `depth` is.
    pub depth_state: Option<Arc<G::DepthState>>,
    /// `None` when a command sets it, or nothing reads it.
    pub blend_color: Option<[f32; 4]>,
    /// Bit `n` is set when vertex buffer binding `n` is read.
    pub vertex_buffers: u32,
}

impl<G: Gpu> Pipeline<G> {
    pub fn layout(&self) -> &Layout {
        &self.state.layout
    }

    pub(crate) fn state(&self) -> &Arc<State<G>> {
        &self.state
    }
}

#[derive(PartialEq, Eq, Hash)]
struct Source {
    words: Arc<[u32]>,
    entry: String,
    specialization: Vec<(u32, u32)>,
}

/// Everything that Metal's pipeline is made of.
#[derive(PartialEq, Eq, Hash)]
struct Key {
    vertex: Source,
    fragment: Option<Source>,
    layout: Arc<Layout>,
    buffers: Vec<api::VertexBuffer>,
    attributes: Vec<api::VertexAttribute>,
    topology: Topology,
    colors: Vec<api::ColorTarget>,
}

impl Key {
    fn words(&self) -> usize {
        self.vertex.words.len() + self.fragment.as_ref().map_or(0, |source| source.words.len())
    }
}

/// Filled by the first thread that asks, while the others wait for it.
type Slot<G> = Arc<OnceLock<Result<Arc<<G as Gpu>::Pipeline>>>>;

struct Cache<G: Gpu> {
    /// With the time each was last asked for.
    slots: HashMap<Arc<Key>, (Slot<G>, u64)>,
    words: usize,
    clock: u64,
}

/// The pipelines of a device. Two threads that ask for the same one get one, and compile once.
pub struct Pipelines<G: Gpu> {
    /// There are few kinds: eight comparisons, writing or not.
    depth_states: Mutex<HashMap<api::DepthDesc, Arc<G::DepthState>>>,
    gpu: Arc<G>,
    cache: Mutex<Cache<G>>,
    by_hand: OnceLock<Translator>,
}

impl<G: Gpu> Pipelines<G> {
    pub fn new(gpu: Arc<G>) -> Self {
        let cache = Cache { slots: HashMap::new(), words: 0, clock: 0 };
        Self { depth_states: Mutex::default(), gpu, cache: Mutex::new(cache), by_hand: OnceLock::new() }
    }

    /// Takes the translator's place, once: for tests with shaders written by hand.
    pub(crate) fn translate_by_hand(&self, translator: Translator) {
        // A second one is not wanted.
        let _ = self.by_hand.set(translator);
    }

    /// Checks what `desc` names. Cheap: the caller holds the lock of the objects.
    pub fn prepare(&self, objects: &Objects<G>, desc: &PipelineDesc<G>) -> Result<Prepared> {
        let source = |stage: &StageDesc| -> Result<Source> {
            let words = objects.shaders.get(stage.shader)?.words.clone();
            if stage.entry.len() > MAX_ENTRY || stage.specialization.len() > MAX_SPECIALIZATION {
                return Err(Error::Unsupported("length of a stage's description"));
            }
            Ok(Source { words, entry: stage.entry.clone(), specialization: stage.specialization.clone() })
        };
        let layout = objects.pipeline_layouts.get(desc.layout)?.layout.clone();
        let (buffers, vertex_buffers) = vertex_buffers(desc)?;
        let attributes = attributes(desc, vertex_buffers)?;
        let colors = colors(desc)?;
        let depth = desc.depth.map(|depth| {
            let format = depth.format.pixel().filter(|_| depth.format.is_depth());
            Ok::<_, Error>((format.ok_or(Error::Unsupported("depth attachment format"))?, depth.test))
        });
        let depth = depth.transpose()?;
        if let Some(viewport) = desc.viewport {
            check_viewport(viewport)?;
        }
        if let Some(scissor) = desc.scissor {
            check_scissor(scissor)?;
        }
        let key = Key {
            vertex: source(&desc.vertex)?,
            fragment: desc.fragment.as_ref().map(source).transpose()?,
            layout,
            buffers,
            attributes,
            topology: desc.topology,
            colors,
        };
        Ok(Prepared {
            key: Arc::new(key),
            cull: desc.cull,
            front_counter_clockwise: desc.front_counter_clockwise,
            viewport: desc.viewport,
            scissor: desc.scissor,
            vertex_buffers,
            depth,
            blend_color: desc.blend_color,
        })
    }

    /// Translates and compiles, which takes long. The caller holds no lock.
    pub fn build(&self, prepared: Prepared) -> Result<Pipeline<G>> {
        let Prepared { key, cull, front_counter_clockwise, viewport, scissor, vertex_buffers, depth, blend_color } =
            prepared;
        let depth_state = depth.map(|(_, test)| self.depth_state(test)).transpose()?;
        let slot = self.slot(&key);
        let made = slot.get_or_init(|| self.compile(&key));
        let metal = match made {
            Ok(metal) => metal.clone(),
            Err(error) => {
                // It may work another time, so the failure is not kept.
                self.forget(&key, &slot);
                return Err(error.clone());
            }
        };
        let state = State {
            layout: key.layout.clone(),
            metal,
            topology: key.topology,
            cull,
            front_counter_clockwise,
            viewport,
            scissor,
            colors: key.colors.iter().map(|color| color.format).collect(),
            depth: depth.map(|(format, _)| format),
            depth_state,
            blend_color,
            vertex_buffers,
        };
        Ok(Pipeline { state: Arc::new(state) })
    }

    fn depth_state(&self, test: api::DepthDesc) -> Result<Arc<G::DepthState>> {
        let mut states = lock(&self.depth_states);
        if let Some(state) = states.get(&test) {
            return Ok(state.clone());
        }
        let state = Arc::new(self.gpu.new_depth_state(&test)?);
        states.insert(test, state.clone());
        Ok(state)
    }

    fn slot(&self, key: &Arc<Key>) -> Slot<G> {
        let cache = &mut *lock(&self.cache);
        cache.clock += 1;
        if let Some((slot, used)) = cache.slots.get_mut(key) {
            *used = cache.clock;
            return slot.clone();
        }
        while !cache.slots.is_empty()
            && (cache.slots.len() >= CACHE_PIPELINES || cache.words + key.words() > CACHE_WORDS)
        {
            let oldest = cache.slots.iter().min_by_key(|(_, (_, used))| *used).map(|(key, _)| key.clone());
            let Some(oldest) = oldest else { break };
            cache.slots.remove(&oldest);
            cache.words -= oldest.words();
        }
        let slot = Slot::<G>::default();
        cache.words += key.words();
        cache.slots.insert(key.clone(), (slot.clone(), cache.clock));
        slot
    }

    fn forget(&self, key: &Arc<Key>, slot: &Slot<G>) {
        let cache = &mut *lock(&self.cache);
        if cache.slots.get(key).is_some_and(|(found, _)| Arc::ptr_eq(found, slot)) {
            cache.slots.remove(key);
            cache.words -= key.words();
        }
    }

    fn compile(&self, key: &Key) -> Result<Arc<G::Pipeline>> {
        let translate = self.by_hand.get().copied().unwrap_or(notvm_msl::translate);
        let library = |source: &Source, stage| -> Result<(G::Library, String)> {
            let options =
                Options { stage, entry: &source.entry, layout: &key.layout, specialization: &source.specialization };
            let msl = translate(&source.words, &options)?;
            Ok((self.gpu.new_library(&msl.source)?, msl.entry))
        };
        let vertex = library(&key.vertex, Stage::Vertex)?;
        let fragment = key.fragment.as_ref().map(|source| library(source, Stage::Fragment)).transpose()?;
        let desc = api::PipelineDesc {
            vertex: Function { library: &vertex.0, name: &vertex.1 },
            fragment: fragment.as_ref().map(|(library, name)| Function { library, name }),
            buffers: &key.buffers,
            attributes: &key.attributes,
            topology: key.topology,
            colors: &key.colors,
        };
        Ok(Arc::new(self.gpu.new_pipeline(&desc)?))
    }
}

/// The vertex buffers by binding, and the bits of the bindings.
fn vertex_buffers<G: Gpu>(desc: &PipelineDesc<G>) -> Result<(Vec<api::VertexBuffer>, u32)> {
    let mut bindings = 0u32;
    let mut buffers = Vec::new();
    if desc.bindings.len() > caps::MAX_VERTEX_BUFFERS as usize {
        return Err(Error::Invalid("number of vertex bindings"));
    }
    for binding in &desc.bindings {
        let index = vertex_buffer_index(binding.binding).ok_or(Error::Invalid("vertex binding number"))?;
        if bindings & 1 << binding.binding != 0 {
            return Err(Error::Invalid("vertex binding given twice"));
        }
        bindings |= 1 << binding.binding;
        if binding.stride > caps::MAX_STRIDE {
            return Err(Error::Invalid("vertex stride"));
        }
        if binding.stride == 0 || !binding.stride.is_multiple_of(4) {
            return Err(Error::Unsupported("vertex stride that is 0 or no multiple of 4"));
        }
        buffers.push(api::VertexBuffer { index, stride: binding.stride, per_instance: binding.per_instance });
    }
    buffers.sort_by_key(|buffer| buffer.index);
    Ok((buffers, bindings))
}

fn attributes<G: Gpu>(desc: &PipelineDesc<G>, bindings: u32) -> Result<Vec<api::VertexAttribute>> {
    let mut locations = 0u32;
    let mut attributes = Vec::new();
    if desc.attributes.len() > caps::MAX_ATTRIBUTES as usize {
        return Err(Error::Invalid("number of vertex attributes"));
    }
    for attribute in &desc.attributes {
        let location = attribute.location;
        if location >= caps::MAX_ATTRIBUTES || locations & 1 << location != 0 {
            return Err(Error::Invalid("vertex attribute location"));
        }
        locations |= 1 << location;
        let index = vertex_buffer_index(attribute.binding)
            .filter(|_| bindings & 1 << attribute.binding != 0)
            .ok_or(Error::Invalid("vertex attribute of no binding"))?;
        let (format, size) = attribute.format.vertex().ok_or(Error::Unsupported("vertex format"))?;
        if attribute.offset.checked_add(size).is_none_or(|end| end > caps::MAX_STRIDE) {
            return Err(Error::Invalid("vertex attribute offset"));
        }
        if !attribute.offset.is_multiple_of(4) {
            return Err(Error::Unsupported("vertex attribute offset that is no multiple of 4"));
        }
        attributes.push(api::VertexAttribute { location, index, format, offset: attribute.offset });
    }
    attributes.sort_by_key(|attribute| attribute.location);
    Ok(attributes)
}

fn colors<G: Gpu>(desc: &PipelineDesc<G>) -> Result<Vec<api::ColorTarget>> {
    if desc.colors.len() > caps::MAX_COLOR_TARGETS {
        return Err(Error::Invalid("number of colour targets"));
    }
    let target = |color: &crate::ColorTarget| {
        let format = color.format.pixel().filter(|_| !color.format.is_depth());
        let format = format.ok_or(Error::Unsupported("colour target format"))?;
        if color.write_mask > 15 {
            return Err(Error::Invalid("colour write mask"));
        }
        Ok(api::ColorTarget { format, write_mask: color.write_mask, blend: color.blend })
    };
    desc.colors.iter().map(target).collect()
}

/// A height below zero turns the picture over, as Vulkan allows.
pub(crate) fn check_viewport(viewport: Viewport) -> Result<()> {
    let Viewport { x, y, width, height, near, far } = viewport;
    let most = 2.0 * caps::MAX_IMAGE_SIDE as f32;
    // A NaN fails every comparison.
    let inside = [x, y, width, height].iter().all(|value| value.abs() <= most);
    let depths = (0.0..=1.0).contains(&near) && (0.0..=1.0).contains(&far);
    if !inside || !depths || width <= 0.0 {
        return Err(Error::Invalid("viewport"));
    }
    Ok(())
}

pub(crate) fn check_scissor(scissor: Rect) -> Result<()> {
    let Rect { x, y, width, height } = scissor;
    if x.checked_add(width).is_none() || y.checked_add(height).is_none() {
        return Err(Error::Invalid("scissor"));
    }
    Ok(())
}

/// A checked description that needs no object any more.
pub struct Prepared {
    key: Arc<Key>,
    cull: Cull,
    front_counter_clockwise: bool,
    viewport: Option<Viewport>,
    scissor: Option<Rect>,
    vertex_buffers: u32,
    depth: Option<(PixelFormat, api::DepthDesc)>,
    blend_color: Option<[f32; 4]>,
}
