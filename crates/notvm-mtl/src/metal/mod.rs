//! Metal 4 behind [`Gpu`]. **All the crate's `unsafe` is in this directory**, and no public
//! signature here takes or gives a raw pointer.
//!
//! - A [`Heap`] is a placement heap of shared memory with one buffer over all of it; textures are
//!   placed in the same heap.
//! - The device has one residency set, and every queue has it.
//! - A queue's counter is a shared event. [`Gpu::wait`] sleeps on it, and an error in the feedback
//!   of a commit loses the whole device and wakes everyone.

mod frame;
mod shared;

use std::ptr::NonNull;
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTL4CommandBuffer, MTL4CommandQueue, MTL4CommitFeedback, MTL4CommitOptions, MTL4Compiler, MTL4CompilerDescriptor,
    MTL4LibraryFunctionDescriptor, MTL4RenderPipelineDescriptor, MTLAllocation, MTLBuffer, MTLColorWriteMask,
    MTLCreateSystemDefaultDevice, MTLDevice, MTLEvent, MTLGPUFamily, MTLHazardTrackingMode, MTLHeap, MTLHeapDescriptor,
    MTLHeapType, MTLLibrary, MTLPrimitiveTopologyClass, MTLRenderPipelineState, MTLResidencySet,
    MTLResidencySetDescriptor, MTLResourceID, MTLResourceOptions, MTLStorageMode, MTLTexture, MTLTextureDescriptor,
    MTLTextureType, MTLTextureUsage, MTLVertexDescriptor, MTLVertexStepFunction,
};

use crate::api::*;
pub use frame::Frames;
use shared::{lock, Loss, QueueShared};

// `MTLCreateSystemDefaultDevice` is only there when CoreGraphics is linked.
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {}

/// Vertex buffers and the root: Metal's buffer indices 0 to 30.
const BUFFER_INDICES: u32 = 31;
const MAX_SIDE: u32 = 16384;

/// The set of everything the GPU may reach.
struct Residency(Mutex<Retained<ProtocolObject<dyn MTLResidencySet>>>);

// SAFETY: the set is only used under the lock.
unsafe impl Send for Residency {}
// SAFETY: as above.
unsafe impl Sync for Residency {}

/// The Mac's GPU.
pub struct Metal {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    compiler: Retained<ProtocolObject<dyn MTL4Compiler>>,
    residency: Arc<Residency>,
    /// Something for a barrier's own encoder to write.
    scratch: Retained<ProtocolObject<dyn MTLBuffer>>,
    loss: Arc<Loss>,
    info: Info,
}

// SAFETY: `MTLDevice` is `Send + Sync`. Apple documents the compiler and buffers as safe to use
// from several threads.
unsafe impl Send for Metal {}
// SAFETY: as above.
unsafe impl Sync for Metal {}

impl Metal {
    /// The default device, or [`Error::NoDevice`] where Metal 4 is missing (before macOS 26, and on
    /// GitHub's Macs): tests that draw end there without failing.
    pub fn new() -> Result<Self> {
        autoreleasepool(|_| {
            let device = MTLCreateSystemDefaultDevice().ok_or(Error::NoDevice)?;
            // Asked first: on an older system the methods and classes of Metal 4 are not there.
            if !device.supportsFamily(MTLGPUFamily::Metal4) {
                return Err(Error::NoDevice);
            }
            let compiler =
                device.newCompilerWithDescriptor_error(&MTL4CompilerDescriptor::new()).map_err(|_| Error::NoDevice)?;
            let residency = device
                .newResidencySetWithDescriptor_error(&MTLResidencySetDescriptor::new())
                .map_err(|_| Error::NoDevice)?;
            let scratch = device.newBufferWithLength_options(16, buffer_options()).ok_or(Error::OutOfMemory)?;
            residency.addAllocation(ProtocolObject::from_ref(&*scratch));
            residency.commit();
            let info = Info {
                name: device.name().to_string(),
                id: device.registryID(),
                memory: device.recommendedMaxWorkingSetSize(),
            };
            let loss = Arc::default();
            Ok(Self { device, compiler, residency: Arc::new(Residency(Mutex::new(residency))), scratch, loss, info })
        })
    }
}

fn buffer_options() -> MTLResourceOptions {
    MTLResourceOptions::StorageModeShared | MTLResourceOptions::HazardTrackingModeUntracked
}

fn allocation(heap: &Heap) -> &ProtocolObject<dyn MTLAllocation> {
    ProtocolObject::from_ref(&*heap.raw)
}

pub struct Heap {
    raw: Retained<ProtocolObject<dyn MTLHeap>>,
    buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    address: u64,
    contents: NonNull<u8>,
    size: u64,
}

// SAFETY: Apple documents heaps and buffers as safe to use from several threads. `contents` points
// into shared memory that lives as long as `buffer`.
unsafe impl Send for Heap {}
// SAFETY: as above; concurrent reads and writes of the bytes give a mix, as the API says.
unsafe impl Sync for Heap {}

impl Heap {
    /// The start of a range inside the heap.
    fn at(&self, offset: u64, len: u64) -> Result<*mut u8> {
        inside(offset, len, self.size)?;
        // SAFETY: the offset was checked to lie inside the buffer's `size` bytes.
        Ok(unsafe { self.contents.as_ptr().add(offset as usize) })
    }
}

fn inside(offset: u64, len: u64, size: u64) -> Result<()> {
    match offset.checked_add(len) {
        Some(end) if end <= size => Ok(()),
        _ => Err(Error::Invalid("range of a heap")),
    }
}

pub struct Texture {
    raw: Retained<ProtocolObject<dyn MTLTexture>>,
    desc: TextureDesc,
    /// Where an attachment is named. Its heap makes it resident already, but Metal's validation
    /// looks for the texture itself.
    named: Option<Arc<Residency>>,
}

impl Drop for Texture {
    fn drop(&mut self) {
        if let Some(residency) = &self.named {
            let residency = lock(&residency.0);
            autoreleasepool(|_| {
                residency.removeAllocation(ProtocolObject::from_ref(&*self.raw));
                residency.commit();
            });
        }
    }
}

// SAFETY: Apple documents textures as safe to use from several threads.
unsafe impl Send for Texture {}
// SAFETY: as above.
unsafe impl Sync for Texture {}

pub struct Library(Retained<ProtocolObject<dyn MTLLibrary>>);

pub struct Pipeline {
    raw: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
}

// SAFETY: Apple documents pipeline states as immutable and safe to use from several threads.
unsafe impl Send for Pipeline {}
// SAFETY: as above.
unsafe impl Sync for Pipeline {}

/// Not made yet.
pub struct Sampler {
    id: u64,
}

/// Not made yet.
pub struct DepthState(());

pub struct Queue {
    raw: Retained<ProtocolObject<dyn MTL4CommandQueue>>,
    shared: Arc<QueueShared>,
}

// SAFETY: Apple documents command queues as safe to use from several threads, and the commits are
// ordered by the lock in `shared`.
unsafe impl Send for Queue {}
// SAFETY: as above.
unsafe impl Sync for Queue {}

fn pixel_format(format: PixelFormat) -> Result<objc2_metal::MTLPixelFormat> {
    use objc2_metal::MTLPixelFormat as P;
    Ok(match format {
        PixelFormat::R8Unorm => P::R8Unorm,
        PixelFormat::RG8Unorm => P::RG8Unorm,
        PixelFormat::RGBA8Unorm => P::RGBA8Unorm,
        PixelFormat::RGBA8UnormSrgb => P::RGBA8Unorm_sRGB,
        PixelFormat::BGRA8Unorm => P::BGRA8Unorm,
        PixelFormat::BGRA8UnormSrgb => P::BGRA8Unorm_sRGB,
        PixelFormat::RGB10A2Unorm => P::RGB10A2Unorm,
        PixelFormat::R16Float => P::R16Float,
        PixelFormat::RGBA16Float => P::RGBA16Float,
        PixelFormat::R32Float => P::R32Float,
        PixelFormat::RGBA32Float => P::RGBA32Float,
        PixelFormat::Depth16Unorm | PixelFormat::Depth32Float => return Err(Error::Unsupported("depth textures")),
    })
}

fn vertex_format(format: VertexFormat) -> objc2_metal::MTLVertexFormat {
    use objc2_metal::MTLVertexFormat as V;
    match format {
        VertexFormat::Float => V::Float,
        VertexFormat::Float2 => V::Float2,
        VertexFormat::Float3 => V::Float3,
        VertexFormat::Float4 => V::Float4,
        VertexFormat::UChar4 => V::UChar4,
        VertexFormat::UChar4Normalized => V::UChar4Normalized,
        VertexFormat::UInt => V::UInt,
        VertexFormat::Int => V::Int,
    }
}

/// Vulkan's bits are red 1 to alpha 8, Metal's alpha 1 to red 8.
fn write_mask(mask: u8) -> MTLColorWriteMask {
    let mut metal = MTLColorWriteMask::None;
    for (bit, color) in [
        (1, MTLColorWriteMask::Red),
        (2, MTLColorWriteMask::Green),
        (4, MTLColorWriteMask::Blue),
        (8, MTLColorWriteMask::Alpha),
    ] {
        if mask & bit != 0 {
            metal |= color;
        }
    }
    metal
}

fn texture_descriptor(desc: &TextureDesc) -> Result<Retained<MTLTextureDescriptor>> {
    // Metal ends the process over a size it cannot have.
    if !(1..=MAX_SIDE).contains(&desc.width) || !(1..=MAX_SIDE).contains(&desc.height) {
        return Err(Error::Invalid("texture size"));
    }
    if desc.levels != 1 || desc.layers != 1 || desc.bytes_per_row.is_some() {
        return Err(Error::Unsupported("levels, layers and linear textures"));
    }
    let format = pixel_format(desc.format)?;
    let descriptor = MTLTextureDescriptor::new();
    descriptor.setTextureType(MTLTextureType::Type2D);
    descriptor.setPixelFormat(format);
    // SAFETY: both sides were just checked to be within Metal's limits.
    unsafe {
        descriptor.setWidth(desc.width as usize);
        descriptor.setHeight(desc.height as usize);
    }
    descriptor.setStorageMode(MTLStorageMode::Shared);
    descriptor.setResourceOptions(buffer_options());
    let mut usage = MTLTextureUsage::Unknown;
    if desc.target {
        usage |= MTLTextureUsage::RenderTarget;
    }
    if desc.sampled {
        usage |= MTLTextureUsage::ShaderRead;
    }
    descriptor.setUsage(usage);
    Ok(descriptor)
}

impl Gpu for Metal {
    type Heap = Heap;
    type Texture = Texture;
    type Library = Library;
    type Pipeline = Pipeline;
    type Sampler = Sampler;
    type DepthState = DepthState;
    type Queue = Queue;
    type Frame = Frames;

    fn info(&self) -> &Info {
        &self.info
    }

    fn new_heap(&self, size: u64) -> Result<Heap> {
        if size == 0 || !size.is_multiple_of(PAGE) {
            return Err(Error::Invalid("heap size"));
        }
        if size > self.info.memory || size > self.device.maxBufferLength() as u64 {
            return Err(Error::OutOfMemory);
        }
        autoreleasepool(|_| {
            let descriptor = MTLHeapDescriptor::new();
            descriptor.setType(MTLHeapType::Placement);
            descriptor.setStorageMode(MTLStorageMode::Shared);
            descriptor.setHazardTrackingMode(MTLHazardTrackingMode::Untracked);
            descriptor.setSize(size as usize);
            let raw = self.device.newHeapWithDescriptor(&descriptor).ok_or(Error::OutOfMemory)?;
            // SAFETY: offset 0 meets every alignment, and the buffer is as long as the heap.
            let buffer = unsafe { raw.newBufferWithLength_options_offset(size as usize, buffer_options(), 0) }
                .ok_or(Error::OutOfMemory)?;
            let contents = buffer.contents().cast::<u8>();
            Ok(Heap { address: buffer.gpuAddress(), raw, buffer, contents, size })
        })
    }

    fn heap_size(&self, heap: &Heap) -> u64 {
        heap.size
    }

    fn heap_address(&self, heap: &Heap) -> u64 {
        heap.address
    }

    fn heap_host_address(&self, heap: &Heap) -> usize {
        heap.contents.as_ptr() as usize
    }

    fn write(&self, heap: &Heap, offset: u64, bytes: &[u8]) -> Result<()> {
        let to = heap.at(offset, bytes.len() as u64)?;
        // SAFETY: `at` checked the range, and `bytes` is Rust memory that no heap overlaps.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len()) };
        Ok(())
    }

    fn write_with(&self, heap: &Heap, offset: u64, len: usize, fill: impl FnOnce(&mut [u8])) -> Result<()> {
        let to = heap.at(offset, len as u64)?;
        // SAFETY: `at` checked the range, whose bytes are those of a shared buffer, zeroed when it
        // was made and so never without a value. The trait's caller sees to it that neither a guest
        // nor the GPU reaches them meanwhile, and no other slice of them lives beside this one.
        fill(unsafe { std::slice::from_raw_parts_mut(to, len) });
        Ok(())
    }

    fn read(&self, heap: &Heap, offset: u64, bytes: &mut [u8]) -> Result<()> {
        let from = heap.at(offset, bytes.len() as u64)?;
        // SAFETY: `at` checked the range, and `bytes` is Rust memory that no heap overlaps.
        unsafe { std::ptr::copy_nonoverlapping(from, bytes.as_mut_ptr(), bytes.len()) };
        Ok(())
    }

    fn set_resident(&self, add: &[&Heap], remove: &[&Heap]) -> Result<()> {
        let residency = lock(&self.residency.0);
        autoreleasepool(|_| {
            for heap in remove {
                residency.removeAllocation(allocation(heap));
            }
            for heap in add {
                residency.addAllocation(allocation(heap));
            }
            residency.commit();
        });
        Ok(())
    }

    fn texture_requirements(&self, desc: &TextureDesc) -> Result<Requirements> {
        autoreleasepool(|_| {
            let needs = self.device.heapTextureSizeAndAlignWithDescriptor(&*texture_descriptor(desc)?);
            Ok(Requirements { size: needs.size as u64, align: needs.align as u64 })
        })
    }

    fn new_texture(&self, heap: &Heap, offset: u64, desc: &TextureDesc) -> Result<Texture> {
        let needs = self.texture_requirements(desc)?;
        if !offset.is_multiple_of(needs.align.max(1)) {
            return Err(Error::Invalid("texture offset"));
        }
        inside(offset, needs.size, heap.size)?;
        autoreleasepool(|_| {
            let descriptor = texture_descriptor(desc)?;
            // SAFETY: the offset is aligned and the texture ends inside the heap, checked above.
            let raw = unsafe { heap.raw.newTextureWithDescriptor_offset(&descriptor, offset as usize) }
                .ok_or(Error::OutOfMemory)?;
            let named = desc.target.then(|| {
                let residency = lock(&self.residency.0);
                residency.addAllocation(ProtocolObject::from_ref(&*raw));
                residency.commit();
                self.residency.clone()
            });
            Ok(Texture { raw, desc: *desc, named })
        })
    }

    fn texture_id(&self, texture: &Texture) -> u64 {
        let id = texture.raw.gpuResourceID();
        // SAFETY: `MTLResourceID` is a `repr(C)` structure of one 64-bit number, which the
        // bindings keep private.
        unsafe { std::mem::transmute::<MTLResourceID, u64>(id) }
    }

    fn new_view(&self, _texture: &Texture, _desc: &ViewDesc) -> Result<Texture> {
        Err(Error::Unsupported("texture views"))
    }

    fn new_sampler(&self, _desc: &SamplerDesc) -> Result<Sampler> {
        Err(Error::Unsupported("samplers"))
    }

    fn sampler_id(&self, sampler: &Sampler) -> u64 {
        sampler.id
    }

    fn new_depth_state(&self, _desc: &DepthDesc) -> Result<DepthState> {
        Err(Error::Unsupported("depth"))
    }

    fn new_library(&self, source: &str) -> Result<Library> {
        autoreleasepool(|_| {
            let library = self.device.newLibraryWithSource_options_error(&NSString::from_str(source), None);
            library.map(Library).map_err(|error| Error::Compile(error.localizedDescription().to_string()))
        })
    }

    fn new_pipeline(&self, desc: &PipelineDesc<'_, Library>) -> Result<Pipeline> {
        autoreleasepool(|_| {
            let function = |f: &Function<'_, Library>| {
                let name = NSString::from_str(f.name);
                // Metal ends the process over a function that is not there.
                if f.library.0.newFunctionWithName(&name).is_none() {
                    return Err(Error::Compile(format!("no function {}", f.name)));
                }
                let descriptor = MTL4LibraryFunctionDescriptor::new();
                descriptor.setLibrary(Some(&f.library.0));
                descriptor.setName(Some(&name));
                Ok(descriptor)
            };
            let pipeline = MTL4RenderPipelineDescriptor::new();
            let vertex = function(&desc.vertex)?;
            pipeline.setVertexFunctionDescriptor(Some(&vertex));
            // Without one, rasterization stays on: Metal refuses a vertex function that returns a
            // position without it. The colour attachments are masked off below instead.
            if let Some(fragment) = &desc.fragment {
                let fragment = function(fragment)?;
                pipeline.setFragmentFunctionDescriptor(Some(&fragment));
            }
            pipeline.setInputPrimitiveTopology(match desc.topology {
                Topology::Points => MTLPrimitiveTopologyClass::Point,
                Topology::Lines | Topology::LineStrip => MTLPrimitiveTopologyClass::Line,
                Topology::Triangles | Topology::TriangleStrip => MTLPrimitiveTopologyClass::Triangle,
            });
            let vertices = vertex_descriptor(desc.buffers, desc.attributes)?;
            pipeline.setVertexDescriptor(Some(&vertices));
            if desc.colors.len() > 8 {
                return Err(Error::Invalid("number of colour targets"));
            }
            if desc.colors.iter().any(|color| color.blend.is_some()) {
                return Err(Error::Unsupported("blending"));
            }
            for (i, color) in desc.colors.iter().enumerate() {
                // SAFETY: Metal has eight attachments, and `i` is below that.
                let attachment = unsafe { pipeline.colorAttachments().objectAtIndexedSubscript(i) };
                attachment.setPixelFormat(pixel_format(color.format)?);
                attachment.setWriteMask(match desc.fragment {
                    Some(_) => write_mask(color.write_mask),
                    None => MTLColorWriteMask::None,
                });
            }
            // One at a time in the process: Apple's compiler crashed or hung (M3 Max, macOS 26)
            // when two threads made pipelines at once.
            static COMPILING: Mutex<()> = Mutex::new(());
            let _compiling = lock(&COMPILING);
            let raw = self
                .compiler
                .newRenderPipelineStateWithDescriptor_compilerTaskOptions_error(&pipeline, None)
                .map_err(|error| Error::Compile(error.localizedDescription().to_string()))?;
            Ok(Pipeline { raw })
        })
    }

    fn new_queue(&self) -> Result<Queue> {
        self.loss.check()?;
        autoreleasepool(|_| {
            let raw = self.device.newMTL4CommandQueue().ok_or(Error::OutOfMemory)?;
            let event = self.device.newSharedEvent().ok_or(Error::OutOfMemory)?;
            raw.addResidencySet(&lock(&self.residency.0));
            Ok(Queue { raw, shared: self.loss.queue(event) })
        })
    }

    fn new_frame(&self) -> Result<Frames> {
        Frames::new(self)
    }

    fn commit(&self, queue: &Queue, frames: &[&Frames], value: u64) -> Result<()> {
        self.loss.check()?;
        let mut given = lock(&queue.shared.given);
        if value <= *given {
            return Err(Error::Invalid("queue counter"));
        }
        // All or nothing: a frame that has not ended, or has run, or is named twice refuses all.
        for (i, frame) in frames.iter().enumerate() {
            if !frame.claim() {
                frames[..i].iter().for_each(|frame| frame.unclaim());
                return Err(Error::Invalid("commit of a frame that has not ended"));
            }
        }
        autoreleasepool(|_| {
            if !frames.is_empty() {
                let mut buffers: Vec<NonNull<ProtocolObject<dyn MTL4CommandBuffer>>> =
                    frames.iter().map(|frame| frame.command_buffer()).collect();
                let options = MTL4CommitOptions::new();
                let loss = self.loss.clone();
                let block = RcBlock::new(move |feedback: NonNull<ProtocolObject<dyn MTL4CommitFeedback>>| {
                    // SAFETY: Metal gives the handler a valid object for the time of the call.
                    let feedback = unsafe { feedback.as_ref() };
                    if let Some(error) = feedback.error() {
                        loss.lose(error.localizedDescription().to_string());
                    }
                });
                // SAFETY: the block has the handler's signature and Metal keeps a copy of it.
                // `buffers` holds `len` ended command buffers that are not in flight, which
                // `claim` checked; the frames are borrowed for the call.
                unsafe {
                    options.addFeedbackHandler(RcBlock::as_ptr(&block));
                    let pointer = NonNull::new(buffers.as_mut_ptr()).ok_or(Error::Invalid("commit"))?;
                    queue.raw.commit_count_options(pointer, buffers.len(), &options);
                }
            }
            let event: &ProtocolObject<dyn MTLEvent> = ProtocolObject::from_ref(&*queue.shared.event);
            queue.raw.signalEvent_value(event, value);
            Ok::<_, Error>(())
        })?;
        *given = value;
        for frame in frames {
            frame.flying(&queue.shared, value);
        }
        Ok(())
    }

    fn completed(&self, queue: &Queue) -> Result<u64> {
        let value = queue.shared.reached();
        // After the value: a loss signals the event, and is recorded first.
        self.loss.check()?;
        Ok(value)
    }

    fn wait(&self, queue: &Queue, value: u64, nanoseconds: u64) -> Result<bool> {
        let done = queue.shared.wait(value, nanoseconds);
        self.loss.check()?;
        Ok(done)
    }
}

fn vertex_descriptor(
    buffers: &[VertexBuffer],
    attributes: &[VertexAttribute],
) -> Result<Retained<MTLVertexDescriptor>> {
    let descriptor = MTLVertexDescriptor::new();
    let index_is_good = |index: u32| (1..BUFFER_INDICES).contains(&index);
    for buffer in buffers {
        if !index_is_good(buffer.index) {
            return Err(Error::Invalid("vertex buffer index"));
        }
        if buffer.stride == 0 {
            return Err(Error::Unsupported("vertex stride 0"));
        }
        // SAFETY: the index was checked to be one of Metal's 31, and the stride is not 0.
        unsafe {
            let layout = descriptor.layouts().objectAtIndexedSubscript(buffer.index as usize);
            layout.setStride(buffer.stride as usize);
            layout.setStepFunction(if buffer.per_instance {
                MTLVertexStepFunction::PerInstance
            } else {
                MTLVertexStepFunction::PerVertex
            });
        }
    }
    for attribute in attributes {
        if attribute.location >= BUFFER_INDICES || !buffers.iter().any(|buffer| buffer.index == attribute.index) {
            return Err(Error::Invalid("vertex attribute"));
        }
        // SAFETY: Metal has 31 attributes, and `location` is below that; the buffer index is one
        // that was checked above. Metal checks the offset when it makes the pipeline.
        unsafe {
            let entry = descriptor.attributes().objectAtIndexedSubscript(attribute.location as usize);
            entry.setFormat(vertex_format(attribute.format));
            entry.setOffset(attribute.offset as usize);
            entry.setBufferIndex(attribute.index as usize);
        }
    }
    Ok(descriptor)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real loss comes by the feedback of a commit; here it is told.
    #[test]
    fn a_loss_wakes_who_waits_and_refuses_what_follows() {
        let Ok(gpu) = Metal::new() else {
            eprintln!("no GPU with Metal 4 here: nothing tested");
            return;
        };
        let queue = gpu.new_queue().unwrap();
        let mut frame = gpu.new_frame().unwrap();
        frame.begin().unwrap();
        frame.end().unwrap();
        gpu.commit(&queue, &[&frame], 1).unwrap();
        assert!(gpu.wait(&queue, 1, 5_000_000_000).unwrap());
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| gpu.wait(&queue, 100, u64::MAX));
            std::thread::sleep(std::time::Duration::from_millis(20));
            gpu.loss.lose("told to".into());
            assert!(matches!(waiter.join(), Ok(Err(Error::Lost(_)))));
        });
        assert!(matches!(gpu.completed(&queue), Err(Error::Lost(_))));
        assert!(matches!(gpu.commit(&queue, &[], 1), Err(Error::Lost(_))));
        assert!(matches!(gpu.wait(&queue, 1, 0), Err(Error::Lost(_))));
        assert!(matches!(gpu.new_queue(), Err(Error::Lost(_))));
        // What had finished is still known to have; nothing else is, though the event says so.
        assert!(queue.shared.finished(1, 0));
        assert!(!queue.shared.finished(2, 0));
        drop(frame);
    }
}
