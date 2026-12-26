//! One command of the stream, read into plain values. Nothing here looks a handle up.
//!
//! The layout is that of venus-protocol (Apache-2.0 or MIT): a command number and flags, then the
//! parameters in the order of the Vulkan function.

use crate::driver::BufferInfo;
use crate::wire::Reader;
use crate::Error;

/// The guest wants an answer in its reply stream.
pub const GENERATE_REPLY: u32 = 1;

/// Command numbers, from `VK_EXT_command_serialization.xml`.
pub mod number {
    pub const CREATE_BUFFER: u32 = 50;
    pub const DESTROY_BUFFER: u32 = 51;
    pub const CREATE_COMMAND_POOL: u32 = 85;
    pub const DESTROY_COMMAND_POOL: u32 = 86;
    pub const ALLOCATE_COMMAND_BUFFERS: u32 = 88;
    pub const FREE_COMMAND_BUFFERS: u32 = 89;
    pub const BEGIN_COMMAND_BUFFER: u32 = 90;
    pub const END_COMMAND_BUFFER: u32 = 91;
    pub const CMD_BIND_PIPELINE: u32 = 93;
    pub const CMD_BIND_DESCRIPTOR_SETS: u32 = 103;
    pub const CMD_BIND_VERTEX_BUFFERS: u32 = 105;
    pub const CMD_DRAW: u32 = 106;
    pub const CMD_PUSH_CONSTANTS: u32 = 132;
    pub const SET_REPLY_STREAM: u32 = 178;
    pub const SEEK_REPLY_STREAM: u32 = 179;
    pub const EXECUTE_STREAMS: u32 = 180;
    pub const CREATE_RING: u32 = 188;
    pub const DESTROY_RING: u32 = 189;
    pub const NOTIFY_RING: u32 = 190;
    pub const WRITE_RING_EXTRA: u32 = 191;
}

/// `VkStructureType` values.
pub mod structure {
    pub const BUFFER_CREATE_INFO: u32 = 12;
    pub const COMMAND_POOL_CREATE_INFO: u32 = 39;
    pub const COMMAND_BUFFER_ALLOCATE_INFO: u32 = 40;
    pub const COMMAND_BUFFER_BEGIN_INFO: u32 = 42;
    pub const RING_CREATE_INFO: u32 = 1_000_384_000;
    pub const RING_MONITOR_INFO: u32 = 1_000_384_006;
    pub const RING_PRIORITY_INFO: u32 = 1_000_384_007;
}

/// Vertex buffers or descriptor sets bound by one command.
pub const MAX_BINDINGS: u32 = 64;
/// Command buffers allocated or freed by one command.
pub const MAX_COMMAND_BUFFERS: u32 = 1024;
/// Bytes of push constants, and where they may end.
pub const MAX_PUSH: u32 = 4096;
/// Command streams named by one command.
pub const MAX_STREAMS: u32 = 64;

/// A range of a shared memory resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub resource: u32,
    pub offset: u64,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RingInfo {
    pub range: Range,
    pub idle_timeout: u64,
    pub head: u64,
    pub tail: u64,
    pub status: u64,
    pub buffer: u64,
    pub buffer_size: u64,
    pub extra: u64,
    pub extra_size: u64,
}

/// A command, with the guest's ids still in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command<'a> {
    CreateBuffer {
        device: u64,
        info: BufferInfo,
        id: u64,
    },
    DestroyBuffer {
        device: u64,
        buffer: u64,
    },
    CreateCommandPool {
        device: u64,
        flags: u32,
        queue_family: u32,
        id: u64,
    },
    DestroyCommandPool {
        device: u64,
        pool: u64,
    },
    AllocateCommandBuffers {
        device: u64,
        pool: u64,
        level: u32,
        ids: Vec<u64>,
    },
    FreeCommandBuffers {
        device: u64,
        pool: u64,
        ids: Vec<u64>,
    },
    Begin {
        buffer: u64,
        flags: u32,
    },
    End {
        buffer: u64,
    },
    BindPipeline {
        buffer: u64,
        bind_point: u32,
        pipeline: u64,
    },
    BindVertexBuffers {
        buffer: u64,
        first: u32,
        buffers: Vec<u64>,
        offsets: Vec<u64>,
    },
    BindDescriptorSets {
        buffer: u64,
        bind_point: u32,
        layout: u64,
        first: u32,
        sets: Vec<u64>,
        dynamic_offsets: Vec<u32>,
    },
    PushConstants {
        buffer: u64,
        layout: u64,
        stages: u32,
        offset: u32,
        data: &'a [u8],
    },
    Draw {
        buffer: u64,
        vertex_count: u32,
        instance_count: u32,
        first_vertex: u32,
        first_instance: u32,
    },
    SetReplyStream(Range),
    SeekReplyStream(u64),
    ExecuteStreams {
        streams: Vec<Range>,
        reply_positions: Option<Vec<u64>>,
    },
    CreateRing {
        ring: u64,
        info: RingInfo,
    },
    DestroyRing {
        ring: u64,
    },
    NotifyRing {
        ring: u64,
        seqno: u32,
    },
    WriteRingExtra {
        ring: u64,
        offset: u64,
        value: u32,
    },
}

/// A structure that takes no extensions: present, of this type, with an empty chain.
fn plain(r: &mut Reader<'_>, kind: u32) -> Result<(), Error> {
    r.required()?;
    if r.u32()? != kind {
        return Err(Error::Invalid("structure type"));
    }
    r.null("structure chain")
}

fn range(r: &mut Reader<'_>) -> Result<Range, Error> {
    Ok(Range { resource: r.u32()?, offset: r.u64()?, size: r.u64()? })
}

fn ring_info(r: &mut Reader<'_>) -> Result<RingInfo, Error> {
    r.required()?;
    if r.u32()? != structure::RING_CREATE_INFO {
        return Err(Error::Invalid("structure type"));
    }
    // A chain is written outside in: every type first, then every body from the inside out.
    let mut chain = Vec::new();
    while r.pointer()? {
        let kind = r.u32()?;
        let known = matches!(kind, structure::RING_MONITOR_INFO | structure::RING_PRIORITY_INFO);
        if !known || chain.contains(&kind) {
            return Err(Error::Unsupported("ring extension"));
        }
        chain.push(kind);
    }
    // Each of the two is one word, which we have no use for yet.
    for _ in &chain {
        r.u32()?;
    }
    let _flags = r.u32()?;
    let range = range(r)?;
    Ok(RingInfo {
        range,
        idle_timeout: r.u64()?,
        head: r.u64()?,
        tail: r.u64()?,
        status: r.u64()?,
        buffer: r.u64()?,
        buffer_size: r.u64()?,
        extra: r.u64()?,
        extra_size: r.u64()?,
    })
}

impl<'a> Command<'a> {
    /// Reads the next command: its number, its flags and what it says.
    pub fn read(r: &mut Reader<'a>) -> Result<(u32, u32, Self), Error> {
        let number = r.u32()?;
        let flags = r.u32()?;
        if flags & !GENERATE_REPLY != 0 {
            return Err(Error::Unsupported("command flags"));
        }
        Ok((number, flags, Self::body(number, r)?))
    }

    fn body(command: u32, r: &mut Reader<'a>) -> Result<Self, Error> {
        use number::*;
        Ok(match command {
            CREATE_BUFFER => {
                let device = r.u64()?;
                plain(r, structure::BUFFER_CREATE_INFO)?;
                let flags = r.u32()?;
                let size = r.u64()?;
                let usage = r.u32()?;
                let sharing_mode = r.u32()?;
                // The queue families only matter to a driver with more than one; read past them.
                let count = r.u32()?;
                let present = r.u64()?;
                if present != 0 {
                    if present != u64::from(count) || count > MAX_BINDINGS {
                        return Err(Error::Invalid("queue families"));
                    }
                    for _ in 0..count {
                        r.u32()?;
                    }
                }
                r.null("allocator")?;
                r.required()?;
                Self::CreateBuffer { device, info: BufferInfo { flags, size, usage, sharing_mode }, id: r.u64()? }
            }
            DESTROY_BUFFER | DESTROY_COMMAND_POOL => {
                let device = r.u64()?;
                let object = r.u64()?;
                r.null("allocator")?;
                if command == DESTROY_BUFFER {
                    Self::DestroyBuffer { device, buffer: object }
                } else {
                    Self::DestroyCommandPool { device, pool: object }
                }
            }
            CREATE_COMMAND_POOL => {
                let device = r.u64()?;
                plain(r, structure::COMMAND_POOL_CREATE_INFO)?;
                let flags = r.u32()?;
                let queue_family = r.u32()?;
                r.null("allocator")?;
                r.required()?;
                Self::CreateCommandPool { device, flags, queue_family, id: r.u64()? }
            }
            ALLOCATE_COMMAND_BUFFERS => {
                let device = r.u64()?;
                plain(r, structure::COMMAND_BUFFER_ALLOCATE_INFO)?;
                let pool = r.u64()?;
                let level = r.u32()?;
                let count = r.u32()?;
                Self::AllocateCommandBuffers { device, pool, level, ids: r.u64_array(count, MAX_COMMAND_BUFFERS)? }
            }
            FREE_COMMAND_BUFFERS => {
                let device = r.u64()?;
                let pool = r.u64()?;
                let count = r.u32()?;
                Self::FreeCommandBuffers { device, pool, ids: r.u64_array(count, MAX_COMMAND_BUFFERS)? }
            }
            BEGIN_COMMAND_BUFFER => {
                let buffer = r.u64()?;
                plain(r, structure::COMMAND_BUFFER_BEGIN_INFO)?;
                let flags = r.u32()?;
                r.null("inheritance")?;
                Self::Begin { buffer, flags }
            }
            END_COMMAND_BUFFER => Self::End { buffer: r.u64()? },
            CMD_BIND_PIPELINE => Self::BindPipeline { buffer: r.u64()?, bind_point: r.u32()?, pipeline: r.u64()? },
            CMD_BIND_VERTEX_BUFFERS => {
                let buffer = r.u64()?;
                let first = r.u32()?;
                let count = r.u32()?;
                Self::BindVertexBuffers {
                    buffer,
                    first,
                    buffers: r.u64_array(count, MAX_BINDINGS)?,
                    offsets: r.u64_array(count, MAX_BINDINGS)?,
                }
            }
            CMD_BIND_DESCRIPTOR_SETS => {
                let buffer = r.u64()?;
                let bind_point = r.u32()?;
                let layout = r.u64()?;
                let first = r.u32()?;
                let count = r.u32()?;
                let sets = r.u64_array(count, MAX_BINDINGS)?;
                let count = r.u32()?;
                Self::BindDescriptorSets {
                    buffer,
                    bind_point,
                    layout,
                    first,
                    sets,
                    dynamic_offsets: r.u32_array(count, MAX_BINDINGS)?,
                }
            }
            CMD_PUSH_CONSTANTS => {
                let buffer = r.u64()?;
                let layout = r.u64()?;
                let stages = r.u32()?;
                let offset = r.u32()?;
                let size = r.u32()?;
                r.array(size)?;
                let end = offset.checked_add(size).ok_or(Error::Limit("push"))?;
                if size == 0 || end > MAX_PUSH || (offset | size) % 4 != 0 {
                    return Err(Error::Invalid("push constant range"));
                }
                Self::PushConstants { buffer, layout, stages, offset, data: r.bytes(size as usize)? }
            }
            CMD_DRAW => Self::Draw {
                buffer: r.u64()?,
                vertex_count: r.u32()?,
                instance_count: r.u32()?,
                first_vertex: r.u32()?,
                first_instance: r.u32()?,
            },
            SET_REPLY_STREAM => {
                r.required()?;
                Self::SetReplyStream(range(r)?)
            }
            SEEK_REPLY_STREAM => Self::SeekReplyStream(r.u64()?),
            EXECUTE_STREAMS => {
                let count = r.u32()?;
                r.array(count)?;
                if count > MAX_STREAMS {
                    return Err(Error::Limit("command streams"));
                }
                let streams = (0..count).map(|_| range(r)).collect::<Result<_, _>>()?;
                // Optional: a length of 0 says it is not there.
                let reply_positions = match r.u64()? {
                    0 => None,
                    n if n == u64::from(count) => Some((0..count).map(|_| r.u64()).collect::<Result<_, _>>()?),
                    _ => return Err(Error::Invalid("array length")),
                };
                let dependencies = r.u32()?;
                r.array(dependencies)?;
                if dependencies != 0 {
                    return Err(Error::Unsupported("stream dependencies"));
                }
                let _flags = r.u32()?;
                Self::ExecuteStreams { streams, reply_positions }
            }
            CREATE_RING => Self::CreateRing { ring: r.u64()?, info: ring_info(r)? },
            DESTROY_RING => Self::DestroyRing { ring: r.u64()? },
            NOTIFY_RING => {
                let ring = r.u64()?;
                let seqno = r.u32()?;
                let _flags = r.u32()?;
                Self::NotifyRing { ring, seqno }
            }
            WRITE_RING_EXTRA => Self::WriteRingExtra { ring: r.u64()?, offset: r.u64()?, value: r.u32()? },
            other => return Err(Error::UnknownCommand(other)),
        })
    }
}
