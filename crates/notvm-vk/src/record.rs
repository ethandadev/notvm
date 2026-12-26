//! Recording: from commands to a checked list. **A stub:** milestone V0 checks and keeps them here.

use std::marker::PhantomData;

use notvm_mtl::Gpu;

use crate::objects::Objects;
use crate::{Cmd, Error, Result};

/// A command buffer while it is recorded.
pub struct Recorder<G: Gpu> {
    commands: usize,
    kind: PhantomData<fn() -> G>,
}

impl<G: Gpu> Default for Recorder<G> {
    fn default() -> Self {
        Self::new()
    }
}

impl<G: Gpu> Recorder<G> {
    pub fn new() -> Self {
        Self { commands: 0, kind: PhantomData }
    }

    /// Looks up every id, checks every range, and adds the command. After an error the recorder is
    /// of no more use.
    pub fn push(&mut self, _objects: &Objects<G>, _command: Cmd<'_, G>) -> Result<()> {
        if self.commands >= crate::caps::MAX_COMMANDS {
            return Err(Error::OutOfMemory);
        }
        self.commands += 1;
        Ok(())
    }

    /// Fails when a rendering is still open.
    pub fn finish(self) -> Result<CommandList<G>> {
        Ok(CommandList { commands: self.commands, kind: PhantomData })
    }
}

/// A recorded command buffer. It needs no table of objects any more: it holds GPU addresses, and
/// keeps the pipelines and textures it uses alive.
pub struct CommandList<G: Gpu> {
    commands: usize,
    kind: PhantomData<fn() -> G>,
}

impl<G: Gpu> CommandList<G> {
    pub fn len(&self) -> usize {
        self.commands
    }

    pub fn is_empty(&self) -> bool {
        self.commands == 0
    }
}
