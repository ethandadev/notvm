//! What the driver promises. A front end reports these numbers and no others, and the core holds
//! itself to them.

/// `minUniformBufferOffsetAlignment`: what Metal asks of a `constant` pointer to a vector.
pub const UNIFORM_ALIGN: u64 = 16;
/// `minStorageBufferOffsetAlignment`.
pub const STORAGE_ALIGN: u64 = 16;
/// Where a buffer may start in its memory.
pub const BUFFER_ALIGN: u64 = 16;
pub const MAX_BUFFER: u64 = 1 << 30;
pub const MAX_ALLOCATION: u64 = 1 << 30;
pub const MAX_IMAGE_SIDE: u32 = 16384;
/// `maxImageArrayLayers`. The most levels of an image follow from its sides.
pub const MAX_IMAGE_LAYERS: u32 = 2048;
/// `maxSamplerAllocationCount`: samplers that live at once.
pub const MAX_SAMPLERS: usize = 4000;
/// `maxSamplerAnisotropy`.
pub const MAX_ANISOTROPY: u8 = 16;
/// The rows of a linear image are multiples of this: what every GPU of Apple's takes.
pub const LINEAR_ALIGN: u64 = 256;
/// Pixels from one row to the next of a picture in a buffer.
pub const MAX_ROW_LENGTH: u32 = MAX_IMAGE_SIDE;
pub const MAX_COLOR_TARGETS: usize = 8;
pub const MAX_VERTEX_BUFFERS: u32 = notvm_msl::layout::MAX_VERTEX_BUFFERS;
pub const MAX_ATTRIBUTES: u32 = 31;
pub const MAX_STRIDE: u32 = 2048;
pub const MAX_SETS: u32 = notvm_msl::layout::MAX_SETS as u32;
pub const MAX_PUSH: u32 = notvm_msl::layout::MAX_PUSH;
/// Dynamic buffers in one pipeline layout, of all its sets: their offsets are in every draw's root.
pub const MAX_DYNAMIC: u32 = 64;
/// Commands in one command buffer.
pub const MAX_COMMANDS: usize = 1 << 22;
