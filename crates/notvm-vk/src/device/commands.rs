//! Command buffers while they are recorded: what a device does for every draw.

mod submit;

use super::Device;
use crate::encode::{encode, Encoded};
use crate::record::{CommandList, Recorder, Room};
use crate::{Cmd, Error, Result};
use notvm_mtl::Gpu;

pub use submit::Submit;

/// `VkCommandBuffer`. The front end keeps it, and uses it from one thread at a time.
pub struct CommandBuffer<G: Gpu> {
    state: State<G>,
    /// `VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT`.
    once: bool,
    /// What the last list recorded here took.
    room: Room,
}

enum State<G: Gpu> {
    Initial,
    /// With the first error, which `end` reports.
    Recording(Box<Recorder<G>>, Result<()>),
    Executable {
        list: CommandList<G>,
        /// Encoded when recording ended; taken by the first submit.
        ready: Option<Encoded<G>>,
    },
    /// Its commands failed, or it was submitted for the one time.
    Invalid,
}

impl<G: Gpu> Default for CommandBuffer<G> {
    fn default() -> Self {
        Self { state: State::Initial, once: false, room: Room::default() }
    }
}

impl<G: Gpu> CommandBuffer<G> {
    /// `vkResetCommandBuffer`: lets the list go. The room it took stays, for the next one.
    pub fn reset(&mut self) {
        self.state = State::Initial;
        self.once = false;
    }
}

impl<G: Gpu> Device<G> {
    pub fn begin(&self, buffer: &mut CommandBuffer<G>, once: bool) -> Result<()> {
        if matches!(buffer.state, State::Recording(..)) {
            return Err(Error::Invalid("beginning a command buffer twice"));
        }
        // The old list is let go first, so that the new one can have its memory.
        buffer.state = State::Initial;
        buffer.state = State::Recording(Box::new(Recorder::with_room(buffer.room)), Ok(()));
        buffer.once = once;
        Ok(())
    }

    /// Records a command. An error is remembered for [`end`](Self::end), as in Vulkan.
    pub fn push(&self, buffer: &mut CommandBuffer<G>, command: Cmd<'_, G>) {
        if let State::Recording(recorder, result @ Ok(())) = &mut buffer.state {
            // Most commands of a frame name nothing, and then the lock is not taken.
            *result = recorder.push_alone(&command).unwrap_or_else(|| recorder.push(&self.read(), command));
        }
    }

    pub fn end(&self, buffer: &mut CommandBuffer<G>) -> Result<()> {
        match std::mem::replace(&mut buffer.state, State::Invalid) {
            State::Recording(recorder, result) => {
                result?;
                let list = recorder.finish()?;
                buffer.room = list.room();
                let ready = Some(self.encode(&list)?);
                buffer.state = State::Executable { list, ready };
                Ok(())
            }
            _ => Err(Error::Invalid("ending a command buffer that was not begun")),
        }
    }

    fn encode(&self, list: &CommandList<G>) -> Result<Encoded<G>> {
        encode(list, self.queue.frame()?, self.uploads.writer())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notvm_mtl::fake::Fake;

    #[test]
    fn a_reset_lets_the_list_go_and_keeps_its_room() {
        let device = Device::new(Fake::new()).unwrap();
        let mut buffer = CommandBuffer::default();
        device.begin(&mut buffer, true).unwrap();
        device.push(&mut buffer, Cmd::Barrier);
        device.end(&mut buffer).unwrap();
        buffer.reset();
        assert!(matches!(buffer.state, State::Initial));
        assert!(!buffer.once);
        assert_eq!(buffer.room.ops, 1);
    }
}
