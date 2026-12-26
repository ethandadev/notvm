//! The queue. **A simple version that works:** it waits for each submit before it returns.
//! Milestone V0 lets work overlap, behind the same functions.

use std::any::Any;
use std::sync::{Arc, Mutex};

use notvm_mtl::Gpu;

use crate::encode::Encoded;
use crate::memory::Memory;
use crate::{lock, Error, Result};

pub struct Queue<G: Gpu> {
    gpu: Arc<G>,
    memory: Arc<Memory<G>>,
    queue: G::Queue,
    state: Mutex<State<G>>,
}

struct State<G: Gpu> {
    /// The number of the last submit.
    last: u64,
    frames: Vec<G::Frame>,
}

impl<G: Gpu> Queue<G> {
    pub fn new(gpu: Arc<G>, memory: Arc<Memory<G>>) -> Result<Self> {
        let queue = gpu.new_queue()?;
        Ok(Self { gpu, memory, queue, state: Mutex::new(State { last: 0, frames: Vec::new() }) })
    }

    /// A frame the GPU is done with, or a new one. Not begun yet.
    pub fn frame(&self) -> Result<G::Frame> {
        match lock(&self.state).frames.pop() {
            Some(frame) => Ok(frame),
            None => Ok(self.gpu.new_frame()?),
        }
    }

    /// Submits encoded lists in order and returns the number of the submit: 1, 2, 3 and so on. The
    /// queue keeps each [`Encoded`] until the GPU is done with it, then takes its frame back and
    /// drops the rest.
    pub fn submit(&self, work: Vec<Encoded<G>>) -> Result<u64> {
        let mut state = lock(&self.state);
        self.memory.commit_residency()?;
        let frames: Vec<_> = work.iter().map(|encoded| &encoded.frame).collect();
        let number = state.last + 1;
        self.gpu.commit(&self.queue, &frames, number)?;
        state.last = number;
        if !self.gpu.wait(&self.queue, number, 10_000_000_000)? {
            return Err(Error::Lost("ten seconds without an answer".into()));
        }
        state.frames.extend(work.into_iter().map(|encoded| encoded.frame));
        Ok(number)
    }

    /// The number of the last submit that is done.
    pub fn completed(&self) -> Result<u64> {
        Ok(self.gpu.completed(&self.queue)?)
    }

    /// Waits for a submit; false when the time is up first.
    pub fn wait(&self, number: u64, nanoseconds: u64) -> Result<bool> {
        Ok(self.gpu.wait(&self.queue, number, nanoseconds)?)
    }

    /// Waits for everything submitted.
    pub fn wait_idle(&self) -> Result<()> {
        let last = lock(&self.state).last;
        while !self.wait(last, 1_000_000_000)? {}
        Ok(())
    }

    /// Drops a thing once every submit made so far is done. For memory, textures and pipelines
    /// that are destroyed: the guest may do that too early.
    pub fn retire(&self, thing: Box<dyn Any + Send>) {
        // Here every submit is done when it returns.
        drop(thing);
    }
}
