//! The other side, as much of it as tests need: writes the streams a guest's driver would.

use crate::command::{number, structure, Range, RingInfo, GENERATE_REPLY};
use crate::driver::BufferInfo;

#[derive(Clone, Debug, Default)]
pub struct Stream {
    pub bytes: Vec<u8>,
}

impl Stream {
    pub fn new() -> Self {
        Self::default()
    }

    fn u32(&mut self, value: u32) -> &mut Self {
        self.bytes.extend(value.to_le_bytes());
        self
    }

    fn u64(&mut self, value: u64) -> &mut Self {
        self.bytes.extend(value.to_le_bytes());
        self
    }

    fn many(&mut self, values: &[u64]) -> &mut Self {
        self.u64(values.len() as u64);
        for &value in values {
            self.u64(value);
        }
        self
    }

    fn command(&mut self, number: u32, reply: bool) -> &mut Self {
        self.u32(number).u32(if reply { GENERATE_REPLY } else { 0 })
    }

    /// A structure with an empty chain.
    fn structure(&mut self, kind: u32) -> &mut Self {
        self.u64(1).u32(kind).u64(0)
    }

    fn range(&mut self, range: Range) -> &mut Self {
        self.u32(range.resource).u64(range.offset).u64(range.size)
    }

    pub fn create_buffer(&mut self, device: u64, info: BufferInfo, id: u64, reply: bool) -> &mut Self {
        self.command(number::CREATE_BUFFER, reply)
            .u64(device)
            .structure(structure::BUFFER_CREATE_INFO)
            .u32(info.flags)
            .u64(info.size)
            .u32(info.usage)
            .u32(info.sharing_mode)
            .u32(0)
            .u64(0)
            .u64(0)
            .u64(1)
            .u64(id)
    }

    pub fn destroy_buffer(&mut self, device: u64, buffer: u64) -> &mut Self {
        self.command(number::DESTROY_BUFFER, false).u64(device).u64(buffer).u64(0)
    }

    pub fn create_command_pool(&mut self, device: u64, id: u64) -> &mut Self {
        self.command(number::CREATE_COMMAND_POOL, false)
            .u64(device)
            .structure(structure::COMMAND_POOL_CREATE_INFO)
            .u32(0)
            .u32(0)
            .u64(0)
            .u64(1)
            .u64(id)
    }

    pub fn destroy_command_pool(&mut self, device: u64, pool: u64) -> &mut Self {
        self.command(number::DESTROY_COMMAND_POOL, false).u64(device).u64(pool).u64(0)
    }

    pub fn allocate_command_buffers(&mut self, device: u64, pool: u64, ids: &[u64], reply: bool) -> &mut Self {
        self.command(number::ALLOCATE_COMMAND_BUFFERS, reply)
            .u64(device)
            .structure(structure::COMMAND_BUFFER_ALLOCATE_INFO)
            .u64(pool)
            .u32(0)
            .u32(ids.len() as u32)
            .many(ids)
    }

    pub fn free_command_buffers(&mut self, device: u64, pool: u64, ids: &[u64]) -> &mut Self {
        self.command(number::FREE_COMMAND_BUFFERS, false).u64(device).u64(pool).u32(ids.len() as u32).many(ids)
    }

    pub fn begin(&mut self, buffer: u64, reply: bool) -> &mut Self {
        self.command(number::BEGIN_COMMAND_BUFFER, reply)
            .u64(buffer)
            .structure(structure::COMMAND_BUFFER_BEGIN_INFO)
            .u32(0)
            .u64(0)
    }

    pub fn end(&mut self, buffer: u64, reply: bool) -> &mut Self {
        self.command(number::END_COMMAND_BUFFER, reply).u64(buffer)
    }

    pub fn draw(&mut self, buffer: u64, vertices: u32) -> &mut Self {
        self.command(number::CMD_DRAW, false).u64(buffer).u32(vertices).u32(1).u32(0).u32(0)
    }

    pub fn bind_vertex_buffers(&mut self, buffer: u64, buffers: &[u64], offsets: &[u64]) -> &mut Self {
        self.command(number::CMD_BIND_VERTEX_BUFFERS, false)
            .u64(buffer)
            .u32(0)
            .u32(buffers.len() as u32)
            .many(buffers)
            .many(offsets)
    }

    pub fn set_reply_stream(&mut self, range: Range) -> &mut Self {
        self.command(number::SET_REPLY_STREAM, false).u64(1).range(range)
    }

    pub fn execute_streams(&mut self, streams: &[Range]) -> &mut Self {
        self.command(number::EXECUTE_STREAMS, false).u32(streams.len() as u32).u64(streams.len() as u64);
        for &range in streams {
            self.range(range);
        }
        self.u64(0).u32(0).u64(0).u32(0)
    }

    /// `monitor` chains a `VkRingMonitorInfoMESA`, as Mesa's driver does.
    pub fn create_ring(&mut self, ring: u64, info: &RingInfo, monitor: bool) -> &mut Self {
        self.command(number::CREATE_RING, false).u64(ring).u64(1).u32(structure::RING_CREATE_INFO);
        if monitor {
            self.u64(1).u32(structure::RING_MONITOR_INFO).u64(0).u32(3_000_000);
        } else {
            self.u64(0);
        }
        self.u32(0).range(info.range);
        for value in [
            info.idle_timeout,
            info.head,
            info.tail,
            info.status,
            info.buffer,
            info.buffer_size,
            info.extra,
            info.extra_size,
        ] {
            self.u64(value);
        }
        self
    }

    pub fn destroy_ring(&mut self, ring: u64) -> &mut Self {
        self.command(number::DESTROY_RING, false).u64(ring)
    }

    pub fn write_ring_extra(&mut self, ring: u64, offset: u64, value: u32) -> &mut Self {
        self.command(number::WRITE_RING_EXTRA, false).u64(ring).u64(offset).u32(value)
    }
}
