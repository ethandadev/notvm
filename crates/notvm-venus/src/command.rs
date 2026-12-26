//! The commands of the transport, read by hand into plain values. All others are read by the
//! types in [`crate::generated`].
//!
//! The layout is that of venus-protocol (Apache-2.0 or MIT): a command number and flags, then the
//! parameters in the order of the Vulkan function.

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
pub const MAX_BINDINGS: usize = 64;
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

/// A command of the transport, which is read by hand: rings and reply streams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    SetReplyStream(Range),
    SeekReplyStream(u64),
    ExecuteStreams { streams: Vec<Range>, reply_positions: Option<Vec<u64>> },
    CreateRing { ring: u64, info: RingInfo },
    DestroyRing { ring: u64 },
    NotifyRing { ring: u64, seqno: u32 },
    WriteRingExtra { ring: u64, offset: u64, value: u32 },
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

impl Command {
    /// What follows the number and the flags, or `None` if the number is not one of these.
    pub fn read(command: u32, r: &mut Reader<'_>) -> Result<Option<Self>, Error> {
        use number::*;
        Ok(Some(match command {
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
            _ => return Ok(None),
        }))
    }
}
