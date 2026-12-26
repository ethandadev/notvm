//! One guest context: its objects and its rings. Used from one thread.

use std::collections::HashMap;

use crate::command::{Command, Range, GENERATE_REPLY};
use crate::driver::{Cmd, Driver, VkError};
use crate::handles::{Kind, Object, Objects, State};
use crate::memory::{Resources, SharedMemory};
use crate::ring::{self, ReplyStream, Ring};
use crate::wire::Reader;
use crate::Error;

/// Rings of one context.
pub const MAX_RINGS: usize = 64;
/// One command stream in shared memory.
pub const MAX_STREAM: u64 = 16 << 20;
/// All the streams that one `vkExecuteCommandStreamsMESA` names.
pub const MAX_EXECUTE: u64 = 64 << 20;

const SUCCESS: i32 = 0;

/// Where a stream came from, which decides what it may say.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    /// Submitted to the context itself: may manage rings.
    Context,
    /// Read from the ring with this id.
    Ring(u64),
    /// Named by another command, which came from this ring or else was submitted to the context.
    /// May not name further streams.
    Indirect(Option<u64>),
}

pub struct Context<D, R> {
    driver: D,
    resources: R,
    objects: Objects,
    rings: HashMap<u64, Ring>,
    /// The reply stream of what is submitted to the context. Each ring has its own.
    reply: Option<ReplyStream>,
    dead: bool,
}

impl<D: Driver, R: Resources> Context<D, R> {
    pub fn new(driver: D, resources: R) -> Self {
        Self { driver, resources, objects: Objects::default(), rings: HashMap::new(), reply: None, dead: false }
    }

    pub fn driver(&self) -> &D {
        &self.driver
    }

    pub fn objects(&self) -> &Objects {
        &self.objects
    }

    /// Whether an error has ended the context.
    pub fn is_dead(&self) -> bool {
        self.dead
    }

    /// Names an object that was made by other means than this decoder, such as a device while
    /// `vkCreateDevice` is not read yet. `device` is 0 for a device.
    pub fn adopt(&mut self, id: u64, kind: Kind, handle: u64, device: u64) -> Result<(), Error> {
        if kind != Kind::Device {
            self.objects.get(device, Kind::Device)?;
        }
        if matches!(kind, Kind::CommandPool | Kind::CommandBuffer) {
            return Err(Error::Unsupported("adopting command pools and buffers"));
        }
        self.objects.insert(id, Object { kind, handle, device, pool: 0, state: State::Initial })
    }

    /// Runs a stream submitted to the context.
    pub fn submit(&mut self, stream: &[u8]) -> Result<(), Error> {
        if self.dead {
            return Err(Error::Dead);
        }
        let result = self.run(stream, Source::Context);
        if result.is_err() {
            self.fail();
        }
        result
    }

    /// Runs what has arrived in a ring, and says how many bytes that was.
    pub fn poll_ring(&mut self, id: u64) -> Result<usize, Error> {
        if self.dead {
            return Err(Error::Dead);
        }
        let ring = self.rings.get(&id).ok_or(Error::Handle(id))?;
        let result = ring.pending().and_then(|bytes| {
            if !bytes.is_empty() {
                // While it says idle, the guest sends a notification with every submit.
                ring.clear_status(ring::IDLE)?;
                ring.set_status(ring::ALIVE)?;
            }
            Ok(bytes)
        });
        let result = result.and_then(|bytes| {
            self.run_ring(id, &bytes)?;
            Ok(bytes.len())
        });
        if result.is_err() {
            self.fail();
        }
        result
    }

    /// Marks a ring idle before its reader sleeps. Poll once more afterwards.
    pub fn set_idle(&self, id: u64) -> Result<(), Error> {
        self.rings.get(&id).ok_or(Error::Handle(id))?.set_status(ring::IDLE)
    }

    fn fail(&mut self) {
        self.dead = true;
        for ring in self.rings.values() {
            // The guest may have taken the memory away; there is nobody else to tell.
            let _ = ring.set_status(ring::FATAL);
        }
    }

    fn run_ring(&mut self, id: u64, bytes: &[u8]) -> Result<(), Error> {
        let mut reader = Reader::new(bytes);
        while !reader.is_empty() {
            let before = reader.remaining();
            self.step(&mut reader, Source::Ring(id))?;
            if let Some(ring) = self.rings.get_mut(&id) {
                ring.consume(before - reader.remaining())?;
            }
        }
        Ok(())
    }

    fn run(&mut self, bytes: &[u8], source: Source) -> Result<(), Error> {
        let mut reader = Reader::new(bytes);
        while !reader.is_empty() {
            self.step(&mut reader, source)?;
        }
        Ok(())
    }

    fn step(&mut self, reader: &mut Reader<'_>, source: Source) -> Result<(), Error> {
        let (number, flags, command) = Command::read(reader)?;
        let result = self.execute(command, source)?;
        if flags & GENERATE_REPLY != 0 {
            self.answer(number, result, source)?;
        }
        Ok(())
    }

    fn memory(&self, resource: u32) -> Result<std::sync::Arc<dyn SharedMemory>, Error> {
        self.resources.get(resource).ok_or(Error::Memory)
    }

    /// The reply stream that `source` sets and writes to. Mesa gives its threads rings of their
    /// own, and one must not move where another's replies go.
    fn reply_stream(&mut self, source: Source) -> Result<&mut Option<ReplyStream>, Error> {
        match source {
            Source::Context | Source::Indirect(None) => Ok(&mut self.reply),
            Source::Ring(id) | Source::Indirect(Some(id)) => {
                Ok(&mut self.rings.get_mut(&id).ok_or(Error::Handle(id))?.reply)
            }
        }
    }

    /// Writes a reply: the command's number, then what [`Reply`] holds.
    fn answer(&mut self, command: u32, reply: Reply, source: Source) -> Result<(), Error> {
        let mut bytes = command.to_le_bytes().to_vec();
        match reply {
            Reply::Nothing => {}
            Reply::Result(result) => bytes.extend(result.to_le_bytes()),
            Reply::Made(result, id) => {
                bytes.extend(result.to_le_bytes());
                bytes.extend(1u64.to_le_bytes());
                bytes.extend(id.to_le_bytes());
            }
            Reply::MadeMany(result, ids) => {
                bytes.extend(result.to_le_bytes());
                bytes.extend((ids.len() as u64).to_le_bytes());
                for id in ids {
                    bytes.extend(id.to_le_bytes());
                }
            }
        }
        // `SetReplyStream` checked that the range is inside its memory.
        let (range, position) = self.reply_stream(source)?.ok_or(Error::Invalid("no reply stream"))?;
        let end = position.checked_add(bytes.len() as u64).filter(|&end| end <= range.size).ok_or(Error::Memory)?;
        self.memory(range.resource)?.write(range.offset + position, &bytes)?;
        *self.reply_stream(source)? = Some((range, end));
        Ok(())
    }

    /// The handle of a command buffer that is being recorded, and the id of its device.
    fn recording(&self, id: u64) -> Result<(u64, u64), Error> {
        let buffer = self.objects.get(id, Kind::CommandBuffer)?;
        if buffer.state != State::Recording {
            return Err(Error::Invalid("command buffer is not recording"));
        }
        Ok((buffer.handle, buffer.device))
    }

    fn handles(&self, ids: &[u64], kind: Kind, device: u64) -> Result<Vec<u64>, Error> {
        ids.iter().map(|&id| Ok(self.objects.child(id, kind, device)?.handle)).collect()
    }

    fn execute(&mut self, command: Command<'_>, source: Source) -> Result<Reply, Error> {
        match command {
            Command::CreateBuffer { device, info, id } => {
                let handle = self.objects.get(device, Kind::Device)?.handle;
                self.objects.check_new(&[id])?;
                let made = self.driver.create_buffer(handle, &info);
                return self.made(made, id, Kind::Buffer, device);
            }
            Command::CreateCommandPool { device, flags, queue_family, id } => {
                let handle = self.objects.get(device, Kind::Device)?.handle;
                self.objects.check_new(&[id])?;
                let made = self.driver.create_command_pool(handle, flags, queue_family);
                return self.made(made, id, Kind::CommandPool, device);
            }
            Command::DestroyBuffer { device, buffer } => {
                let handle = self.objects.get(device, Kind::Device)?.handle;
                // Destroying `VK_NULL_HANDLE` is allowed and does nothing.
                if buffer != 0 {
                    let object = self.objects.child(buffer, Kind::Buffer, device)?;
                    self.driver.destroy_buffer(handle, object.handle);
                    self.objects.remove(buffer);
                }
            }
            Command::DestroyCommandPool { device, pool } => {
                let handle = self.objects.get(device, Kind::Device)?.handle;
                if pool != 0 {
                    let object = self.objects.child(pool, Kind::CommandPool, device)?;
                    self.driver.destroy_command_pool(handle, object.handle);
                    self.objects.remove(pool);
                    self.objects.remove_pool_members(pool);
                }
            }
            Command::AllocateCommandBuffers { device, pool, level, ids } => {
                let handle = self.objects.get(device, Kind::Device)?.handle;
                let pool_handle = self.objects.child(pool, Kind::CommandPool, device)?.handle;
                self.objects.check_new(&ids)?;
                if ids.is_empty() || level > 1 {
                    return Err(Error::Invalid("command buffer allocation"));
                }
                let count = ids.len() as u32;
                let made = self.driver.allocate_command_buffers(handle, pool_handle, level, count);
                let handles = match made {
                    Ok(handles) => handles,
                    Err(error) => return Ok(Reply::MadeMany(error, vec![0; ids.len()])),
                };
                if handles.len() != ids.len() {
                    return Err(Error::Invalid("driver's command buffer count"));
                }
                for (&id, handle) in ids.iter().zip(handles) {
                    let object = Object { kind: Kind::CommandBuffer, handle, device, pool, state: State::Initial };
                    self.objects.insert(id, object)?;
                }
                return Ok(Reply::MadeMany(SUCCESS, ids));
            }
            Command::FreeCommandBuffers { device, pool, ids } => {
                let handle = self.objects.get(device, Kind::Device)?.handle;
                let pool_handle = self.objects.child(pool, Kind::CommandPool, device)?.handle;
                let mut handles = Vec::new();
                let mut freed = ids;
                freed.retain(|&id| id != 0);
                freed.sort_unstable();
                freed.dedup();
                for &id in &freed {
                    let object = self.objects.get(id, Kind::CommandBuffer)?;
                    if object.pool != pool {
                        return Err(Error::Handle(id));
                    }
                    handles.push(object.handle);
                }
                self.driver.free_command_buffers(handle, pool_handle, &handles);
                for id in freed {
                    self.objects.remove(id);
                }
            }
            Command::Begin { buffer, flags } => {
                let object = self.objects.get(buffer, Kind::CommandBuffer)?;
                if object.state == State::Recording {
                    return Err(Error::Invalid("command buffer is already recording"));
                }
                let result = self.driver.begin_command_buffer(object.handle, flags);
                if result.is_ok() {
                    self.objects.set_state(buffer, State::Recording);
                }
                return Ok(Reply::Result(result.err().unwrap_or(SUCCESS)));
            }
            Command::End { buffer } => {
                let (handle, _) = self.recording(buffer)?;
                let result = self.driver.end_command_buffer(handle);
                let state = if result.is_ok() { State::Executable } else { State::Initial };
                self.objects.set_state(buffer, state);
                return Ok(Reply::Result(result.err().unwrap_or(SUCCESS)));
            }
            Command::BindPipeline { buffer, bind_point, pipeline } => {
                let (handle, device) = self.recording(buffer)?;
                let pipeline = self.objects.child(pipeline, Kind::Pipeline, device)?.handle;
                self.driver.record(handle, Cmd::BindPipeline { bind_point, pipeline });
            }
            Command::BindVertexBuffers { buffer, first, buffers, offsets } => {
                let (handle, device) = self.recording(buffer)?;
                // `VK_NULL_HANDLE` is a binding of no buffer.
                let buffers = buffers
                    .iter()
                    .map(|&id| if id == 0 { Ok(0) } else { Ok(self.objects.child(id, Kind::Buffer, device)?.handle) })
                    .collect::<Result<Vec<_>, Error>>()?;
                self.driver.record(handle, Cmd::BindVertexBuffers { first, buffers, offsets });
            }
            Command::BindDescriptorSets { buffer, bind_point, layout, first, sets, dynamic_offsets } => {
                let (handle, device) = self.recording(buffer)?;
                let layout = self.objects.child(layout, Kind::PipelineLayout, device)?.handle;
                let sets = self.handles(&sets, Kind::DescriptorSet, device)?;
                self.driver
                    .record(handle, Cmd::BindDescriptorSets { bind_point, layout, first, sets, dynamic_offsets });
            }
            Command::PushConstants { buffer, layout, stages, offset, data } => {
                let (handle, device) = self.recording(buffer)?;
                let layout = self.objects.child(layout, Kind::PipelineLayout, device)?.handle;
                self.driver.record(handle, Cmd::PushConstants { layout, stages, offset, data: data.to_vec() });
            }
            Command::Draw { buffer, vertex_count, instance_count, first_vertex, first_instance } => {
                let (handle, _) = self.recording(buffer)?;
                self.driver.record(handle, Cmd::Draw { vertex_count, instance_count, first_vertex, first_instance });
            }
            Command::SetReplyStream(range) => {
                let memory = self.memory(range.resource)?;
                range.offset.checked_add(range.size).filter(|&end| end <= memory.len()).ok_or(Error::Memory)?;
                *self.reply_stream(source)? = Some((range, 0));
            }
            Command::SeekReplyStream(position) => self.seek(position, source)?,
            Command::ExecuteStreams { streams, reply_positions } => {
                self.execute_streams(&streams, reply_positions.as_deref(), source)?
            }
            Command::CreateRing { ring, info } => {
                self.manages_rings(source)?;
                if self.rings.len() >= MAX_RINGS {
                    return Err(Error::Limit("rings"));
                }
                if ring == 0 || self.rings.contains_key(&ring) {
                    return Err(Error::Handle(ring));
                }
                let made = Ring::new(self.memory(info.range.resource)?, &info)?;
                self.rings.insert(ring, made);
            }
            Command::DestroyRing { ring } => {
                self.manages_rings(source)?;
                self.rings.remove(&ring).ok_or(Error::Handle(ring))?;
            }
            // A notification only wakes a reader; whoever owns the threads does that.
            Command::NotifyRing { ring, seqno: _ } => {
                self.manages_rings(source)?;
                if !self.rings.contains_key(&ring) {
                    return Err(Error::Handle(ring));
                }
            }
            Command::WriteRingExtra { ring, offset, value } => {
                self.rings.get(&ring).ok_or(Error::Handle(ring))?.write_extra(offset, value)?
            }
        }
        Ok(Reply::Nothing)
    }

    fn made(&mut self, made: Result<u64, VkError>, id: u64, kind: Kind, device: u64) -> Result<Reply, Error> {
        match made {
            Ok(handle) => {
                let object = Object { kind, handle, device, pool: 0, state: State::Initial };
                self.objects.insert(id, object)?;
                Ok(Reply::Made(SUCCESS, id))
            }
            Err(error) => Ok(Reply::Made(error, 0)),
        }
    }

    fn manages_rings(&self, source: Source) -> Result<(), Error> {
        match source {
            Source::Context | Source::Indirect(None) => Ok(()),
            _ => Err(Error::Invalid("ring management inside a ring")),
        }
    }

    fn seek(&mut self, position: u64, source: Source) -> Result<(), Error> {
        match self.reply_stream(source)? {
            Some((range, at)) if position <= range.size => {
                *at = position;
                Ok(())
            }
            _ => Err(Error::Memory),
        }
    }

    fn execute_streams(
        &mut self,
        streams: &[Range],
        reply_positions: Option<&[u64]>,
        source: Source,
    ) -> Result<(), Error> {
        let inner = match source {
            Source::Context => Source::Indirect(None),
            Source::Ring(id) => Source::Indirect(Some(id)),
            Source::Indirect(_) => return Err(Error::Invalid("streams inside a stream")),
        };
        let mut total = 0u64;
        for (i, range) in streams.iter().enumerate() {
            total = total.saturating_add(range.size);
            if range.size > MAX_STREAM || total > MAX_EXECUTE {
                return Err(Error::Limit("command stream"));
            }
            // Copied first: the guest can still write while we read.
            let mut bytes = vec![0; range.size as usize];
            self.memory(range.resource)?.read(range.offset, &mut bytes)?;
            if let Some(position) = reply_positions.and_then(|all| all.get(i)) {
                self.seek(*position, source)?;
            }
            self.run(&bytes, inner)?;
        }
        Ok(())
    }
}

/// What a command answers with.
enum Reply {
    Nothing,
    Result(i32),
    Made(i32, u64),
    MadeMany(i32, Vec<u64>),
}
