//! One guest context: its objects and its rings. Used from one thread.

use std::collections::HashMap;
use std::time::Duration;

use crate::codec::Writer;
use crate::command::{self, number, Range, GENERATE_REPLY, MAX_BINDINGS, MAX_PUSH};
use crate::driver::{Cmd, Driver};
use crate::generated::{
    CmdBindDescriptorSets, CmdBindPipeline, CmdBindVertexBuffers, CmdDraw, CmdPushConstants, Command, Reply,
};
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
/// The longest a `vkQueueWaitIdle` or `vkDeviceWaitIdle` may hold the context. A guest whose work
/// takes longer is told that the device is lost: these two have no way to say "not yet". Waits on
/// fences and semaphores never wait at all (see [`Context`]).
pub const MAX_WAIT: Duration = Duration::from_secs(1);

/// Where a stream came from, which decides what it may say.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// Submitted to the context itself: may manage rings.
    Context,
    /// Read from the ring with this id.
    Ring(u64),
    /// Named by another command, which came from this ring or else was submitted to the context.
    /// May not name further streams.
    Indirect(Option<u64>),
}

/// What a command leaves to do after it.
pub(crate) enum Outcome {
    Done(Option<Reply>),
    /// It waits for something that has not come: leave it in the ring and try again.
    Stall,
}

/// Commands run one after another on the caller's thread. `vkWaitForFences` and
/// `vkWaitSemaphores` are passed on with a timeout of 0, so the answer is `VK_TIMEOUT` until the
/// work is done and the guest asks again: no wait of a guest keeps the context's thread.
pub struct Context<D, R> {
    pub(crate) driver: D,
    resources: R,
    pub(crate) objects: Objects,
    rings: HashMap<u64, Ring>,
    /// The reply stream of what is submitted to the context. Each ring has its own.
    reply: Option<ReplyStream>,
    /// The last virtqueue sequence number submitted for each ring.
    virtqueue: HashMap<u64, u64>,
    dead: bool,
}

impl<D: Driver, R: Resources> Context<D, R> {
    pub fn new(driver: D, resources: R) -> Self {
        Self {
            driver,
            resources,
            objects: Objects::default(),
            rings: HashMap::new(),
            reply: None,
            virtqueue: HashMap::new(),
            dead: false,
        }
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

    /// Names an object that was made by other means than this decoder. `device` is 0 for an
    /// instance, a physical device and a device.
    pub fn adopt(&mut self, id: u64, kind: Kind, handle: u64, device: u64) -> Result<(), Error> {
        if !matches!(kind, Kind::Instance | Kind::PhysicalDevice | Kind::Device) {
            self.objects.get(device, Kind::Device)?;
        }
        if matches!(kind, Kind::CommandPool | Kind::CommandBuffer) {
            return Err(Error::Unsupported("adopting command pools and buffers"));
        }
        self.objects.insert(id, Object { kind, handle, device, pool: 0, size: 0, state: State::Initial })
    }

    /// The handle and size of the device memory with the guest's id `id`, for whoever makes the
    /// resource that the guest maps it through (virtio-gpu's blob).
    pub fn memory_object(&self, id: u64) -> Option<(u64, u64)> {
        let object = self.objects.get(id, Kind::DeviceMemory).ok()?;
        Some((object.handle, object.size))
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
        let result = result.and_then(|bytes| self.run_ring(id, &bytes));
        if result.is_err() {
            self.fail();
        }
        result
    }

    /// Whether a ring has done all up to `seqno`.
    pub(crate) fn ring_reached(&self, id: u64, seqno: u64) -> Result<bool, Error> {
        Ok(self.rings.get(&id).ok_or(Error::Handle(id))?.reached(seqno))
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

    fn run_ring(&mut self, id: u64, bytes: &[u8]) -> Result<usize, Error> {
        let mut reader = Reader::new(bytes);
        let mut done = 0;
        while !reader.is_empty() {
            let before = reader.remaining();
            if !self.step(&mut reader, Source::Ring(id))? {
                break;
            }
            let length = before - reader.remaining();
            done += length;
            if let Some(ring) = self.rings.get_mut(&id) {
                ring.consume(length)?;
            }
        }
        Ok(done)
    }

    fn run(&mut self, bytes: &[u8], source: Source) -> Result<(), Error> {
        let mut reader = Reader::new(bytes);
        while !reader.is_empty() {
            if !self.step(&mut reader, source)? {
                return Err(Error::Invalid("a wait outside a ring"));
            }
        }
        Ok(())
    }

    /// Runs one command; `false` if it has to stay in its ring for now.
    fn step(&mut self, reader: &mut Reader<'_>, source: Source) -> Result<bool, Error> {
        reader.next_command();
        let command = reader.u32()?;
        let flags = reader.u32()?;
        if flags & !GENERATE_REPLY != 0 {
            return Err(Error::Unsupported("command flags"));
        }
        let wants_reply = flags & GENERATE_REPLY != 0;
        // The commands of a draw are read here, without the box that the others go into.
        let outcome = match command {
            number::CMD_DRAW => self.draw(CmdDraw::read(reader)?)?,
            number::CMD_BIND_VERTEX_BUFFERS => self.bind_vertex_buffers(CmdBindVertexBuffers::read(reader)?)?,
            number::CMD_BIND_DESCRIPTOR_SETS => self.bind_descriptor_sets(CmdBindDescriptorSets::read(reader)?)?,
            number::CMD_PUSH_CONSTANTS => self.push_constants(CmdPushConstants::read(reader)?)?,
            number::CMD_BIND_PIPELINE => self.bind_pipeline(CmdBindPipeline::read(reader)?)?,
            _ => {
                if let Some(transport) = command::Command::read(command, reader)? {
                    self.transport(transport, source)?;
                    Outcome::Done(None)
                } else {
                    let read = Command::read(command, reader)?.ok_or(Error::UnknownCommand(command))?;
                    self.execute(read, source)?
                }
            }
        };
        match outcome {
            Outcome::Stall => Ok(false),
            Outcome::Done(reply) => {
                if wants_reply {
                    self.answer(command, reply, source)?;
                }
                Ok(true)
            }
        }
    }

    pub(crate) fn submit_virtqueue(&mut self, ring: u64, seqno: u64) -> Result<(), Error> {
        if !self.rings.contains_key(&ring) {
            return Err(Error::Handle(ring));
        }
        let last = self.virtqueue.entry(ring).or_insert(0);
        *last = (*last).max(seqno);
        Ok(())
    }

    pub(crate) fn virtqueue_reached(&self, ring: u64) -> u64 {
        self.virtqueue.get(&ring).copied().unwrap_or(0)
    }

    pub(crate) fn memory(&self, resource: u32) -> Result<std::sync::Arc<dyn SharedMemory>, Error> {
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

    /// Writes a reply: the command's number, then what `reply` holds.
    fn answer(&mut self, command: u32, reply: Option<Reply>, source: Source) -> Result<(), Error> {
        let mut writer = Writer::default();
        writer.u32(command);
        if let Some(reply) = reply {
            reply.write(&mut writer);
        }
        let bytes = writer.bytes;
        // `SetReplyStream` checked that the range is inside its memory.
        let (range, position) = self.reply_stream(source)?.ok_or(Error::Invalid("no reply stream"))?;
        let end = position.checked_add(bytes.len() as u64).filter(|&end| end <= range.size).ok_or(Error::Memory)?;
        self.memory(range.resource)?.write(range.offset + position, &bytes)?;
        *self.reply_stream(source)? = Some((range, end));
        Ok(())
    }

    /// The handle of a command buffer that is being recorded, and the id of its device.
    pub(crate) fn recording(&self, id: u64) -> Result<(u64, u64), Error> {
        let buffer = self.objects.get(id, Kind::CommandBuffer)?;
        if buffer.state != State::Recording {
            return Err(Error::Invalid("command buffer is not recording"));
        }
        Ok((buffer.handle, buffer.device))
    }

    fn handle_of(&self, id: u64, kind: Kind, device: u64) -> Result<u64, Error> {
        Ok(self.objects.child(id, kind, device)?.handle)
    }

    fn handles_of(&self, ids: &mut [u64], kind: Kind, device: u64) -> Result<(), Error> {
        for id in ids {
            *id = self.handle_of(*id, kind, device)?;
        }
        Ok(())
    }

    fn record(&mut self, buffer: u64, command: Cmd) -> Outcome {
        self.driver.record(buffer, command);
        Outcome::Done(None)
    }

    fn draw(&mut self, c: CmdDraw) -> Result<Outcome, Error> {
        let (buffer, _) = self.recording(c.command_buffer)?;
        let draw = Cmd::Draw {
            vertex_count: c.vertex_count,
            instance_count: c.instance_count,
            first_vertex: c.first_vertex,
            first_instance: c.first_instance,
        };
        Ok(self.record(buffer, draw))
    }

    fn bind_pipeline(&mut self, c: CmdBindPipeline) -> Result<Outcome, Error> {
        let (buffer, device) = self.recording(c.command_buffer)?;
        let pipeline = self.handle_of(c.pipeline, Kind::Pipeline, device)?;
        Ok(self.record(buffer, Cmd::BindPipeline { bind_point: c.pipeline_bind_point as u32, pipeline }))
    }

    fn bind_vertex_buffers(&mut self, c: CmdBindVertexBuffers) -> Result<Outcome, Error> {
        let (buffer, device) = self.recording(c.command_buffer)?;
        let count = c.binding_count as usize;
        if count > MAX_BINDINGS || c.buffers.len() != count || c.offsets.len() != count {
            return Err(Error::Limit("vertex buffers"));
        }
        let mut buffers = c.buffers;
        for id in &mut buffers {
            // `VK_NULL_HANDLE` is a binding of no buffer.
            if *id != 0 {
                *id = self.handle_of(*id, Kind::Buffer, device)?;
            }
        }
        let bind = Cmd::BindVertexBuffers { first: c.first_binding, buffers, offsets: c.offsets };
        Ok(self.record(buffer, bind))
    }

    fn bind_descriptor_sets(&mut self, c: CmdBindDescriptorSets) -> Result<Outcome, Error> {
        let (buffer, device) = self.recording(c.command_buffer)?;
        let count = c.descriptor_set_count as usize;
        if count > MAX_BINDINGS || c.descriptor_sets.len() != count || c.dynamic_offsets.len() > MAX_BINDINGS {
            return Err(Error::Limit("descriptor sets"));
        }
        let layout = self.handle_of(c.layout, Kind::PipelineLayout, device)?;
        let mut sets = c.descriptor_sets;
        self.handles_of(&mut sets, Kind::DescriptorSet, device)?;
        let bind = Cmd::BindDescriptorSets {
            bind_point: c.pipeline_bind_point as u32,
            layout,
            first: c.first_set,
            sets,
            dynamic_offsets: c.dynamic_offsets,
        };
        Ok(self.record(buffer, bind))
    }

    fn push_constants(&mut self, c: CmdPushConstants) -> Result<Outcome, Error> {
        let (buffer, device) = self.recording(c.command_buffer)?;
        let layout = self.handle_of(c.layout, Kind::PipelineLayout, device)?;
        let end = c.offset.checked_add(c.size).ok_or(Error::Limit("push"))?;
        if c.size == 0 || end > MAX_PUSH || !(c.offset | c.size).is_multiple_of(4) || c.values.len() != c.size as usize
        {
            return Err(Error::Invalid("push constant range"));
        }
        let push = Cmd::PushConstants { layout, stages: c.stage_flags, offset: c.offset, data: c.values };
        Ok(self.record(buffer, push))
    }

    fn transport(&mut self, command: command::Command, source: Source) -> Result<(), Error> {
        use command::Command;
        match command {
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
                self.virtqueue.remove(&ring);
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
        Ok(())
    }

    pub(crate) fn manages_rings(&self, source: Source) -> Result<(), Error> {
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
