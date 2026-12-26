//! The queue. Submits overlap: the queue keeps what a submit uses until the GPU has reached its
//! number, then uses the frame again and drops the rest.

use std::any::Any;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use notvm_mtl::{Frame, Gpu};

use crate::encode::Encoded;
use crate::memory::{Memory, Writer};
use crate::{lock, Result};

/// Frames that are kept for another use; more are dropped.
const KEPT: usize = 64;

pub struct Queue<G: Gpu> {
    gpu: Arc<G>,
    memory: Arc<Memory<G>>,
    counter: Arc<Counter<G>>,
    state: Mutex<State<G>>,
}

/// How far the GPU is, for whoever must ask without the queue itself: a semaphore that a submit
/// has still to signal. It keeps the GPU's queue alive as long as one does.
pub(crate) trait Progress: Send + Sync {
    /// The number of the last submit that is done.
    fn completed(&self) -> Result<u64>;
    /// Waits for a submit; false when the time is up first.
    fn wait(&self, number: u64, nanoseconds: u64) -> Result<bool>;
}

struct Counter<G: Gpu> {
    gpu: Arc<G>,
    queue: G::Queue,
}

impl<G: Gpu> Progress for Counter<G> {
    fn completed(&self) -> Result<u64> {
        Ok(self.gpu.completed(&self.queue)?)
    }

    fn wait(&self, number: u64, nanoseconds: u64) -> Result<bool> {
        Ok(self.gpu.wait(&self.queue, number, nanoseconds)?)
    }
}

struct State<G: Gpu> {
    /// The number of the last submit.
    last: u64,
    /// The submits that are not known to be done, oldest first.
    flight: VecDeque<Flight<G>>,
    frames: Vec<G::Frame>,
    /// Things to drop once the submit with this number is done, oldest first.
    retired: VecDeque<(u64, Box<dyn Any + Send>)>,
    /// The next submit starts after all before it.
    order: bool,
}

/// What one submit uses.
struct Flight<G: Gpu> {
    number: u64,
    frames: Vec<G::Frame>,
    rest: Vec<Rest<G>>,
}

/// An [`Encoded`] without its frame.
type Rest<G> = (Writer<G>, Vec<Arc<dyn Any + Send + Sync>>);

/// What a collection takes out. It is dropped after the lock is let go.
struct Garbage<G: Gpu> {
    _frames: Vec<G::Frame>,
    _rest: Vec<Rest<G>>,
    _things: Vec<Box<dyn Any + Send>>,
}

impl<G: Gpu> Default for Garbage<G> {
    fn default() -> Self {
        Self { _frames: Vec::new(), _rest: Vec::new(), _things: Vec::new() }
    }
}

impl<G: Gpu> State<G> {
    /// Takes out what the submits up to `done` used. `reuse` keeps their frames.
    fn collect(&mut self, done: u64, reuse: bool, garbage: &mut Garbage<G>) {
        while self.flight.front().is_some_and(|flight| flight.number <= done) {
            let Some(flight) = self.flight.pop_front() else { break };
            for frame in flight.frames {
                if reuse && self.frames.len() < KEPT {
                    self.frames.push(frame);
                } else {
                    garbage._frames.push(frame);
                }
            }
            garbage._rest.extend(flight.rest);
        }
        while self.retired.front().is_some_and(|&(number, _)| number <= done) {
            let Some((_, thing)) = self.retired.pop_front() else { break };
            garbage._things.push(thing);
        }
    }
}

impl<G: Gpu> Queue<G> {
    pub fn new(gpu: Arc<G>, memory: Arc<Memory<G>>) -> Result<Self> {
        let queue = gpu.new_queue()?;
        let state =
            State { last: 0, flight: VecDeque::new(), frames: Vec::new(), retired: VecDeque::new(), order: false };
        let counter = Arc::new(Counter { gpu: gpu.clone(), queue });
        Ok(Self { gpu, memory, counter, state: Mutex::new(state) })
    }

    /// Collects what is done. After a loss everything counts as done, and the error is returned.
    fn collect(&self, state: &mut State<G>, garbage: &mut Garbage<G>) -> Result<u64> {
        match self.gpu.completed(&self.counter.queue) {
            Ok(done) => {
                state.collect(done, true, garbage);
                Ok(done)
            }
            Err(error) => {
                state.collect(u64::MAX, false, garbage);
                Err(error.into())
            }
        }
    }

    /// A frame the GPU is done with, or a new one. Not begun yet.
    pub fn frame(&self) -> Result<G::Frame> {
        let mut garbage = Garbage::default();
        let mut state = lock(&self.state);
        self.collect(&mut state, &mut garbage)?;
        match state.frames.pop() {
            Some(frame) => Ok(frame),
            None => Ok(self.gpu.new_frame()?),
        }
    }

    /// Submits encoded lists in order and returns the number of the submit: 1, 2, 3 and so on. The
    /// queue keeps each [`Encoded`] until the GPU is done with it, then takes its frame back and
    /// drops the rest. It does not wait for the GPU.
    pub fn submit(&self, work: Vec<Encoded<G>>) -> Result<u64> {
        let mut garbage = Garbage::default();
        let mut state = lock(&self.state);
        self.collect(&mut state, &mut garbage)?;
        self.memory.commit_residency()?;
        let mut frames = Vec::with_capacity(work.len() + 1);
        if state.order {
            let mut frame = match state.frames.pop() {
                Some(frame) => frame,
                None => self.gpu.new_frame()?,
            };
            frame.begin()?;
            frame.barrier();
            frame.end()?;
            frames.push(frame);
        }
        let mut rest = Vec::with_capacity(work.len());
        for Encoded { frame, uploads, keep } in work {
            frames.push(frame);
            rest.push((uploads, keep));
        }
        let number = state.last + 1;
        self.gpu.commit(&self.counter.queue, &frames.iter().collect::<Vec<_>>(), number)?;
        state.last = number;
        state.order = false;
        state.flight.push_back(Flight { number, frames, rest });
        Ok(number)
    }

    /// Makes the next submit start only when all before it are done, as a wait for a semaphore
    /// asks: without it, or a barrier in the commands, submits overlap on the GPU too.
    pub fn order(&self) {
        lock(&self.state).order = true;
    }

    /// The number of the last submit that is done.
    pub fn completed(&self) -> Result<u64> {
        self.counter.completed()
    }

    /// The same counter every time, so that two can be told to be of one queue.
    pub(crate) fn progress(&self) -> Arc<dyn Progress> {
        self.counter.clone()
    }

    /// Waits for a submit; false when the time is up first.
    pub fn wait(&self, number: u64, nanoseconds: u64) -> Result<bool> {
        let done = self.gpu.wait(&self.counter.queue, number, nanoseconds);
        if !matches!(done, Ok(false)) {
            let mut garbage = Garbage::default();
            let mut state = lock(&self.state);
            // A loss is in `done` too.
            let _ = self.collect(&mut state, &mut garbage);
        }
        Ok(done?)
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
        let mut garbage = Garbage::default();
        let mut state = lock(&self.state);
        let done = self.collect(&mut state, &mut garbage).unwrap_or(u64::MAX);
        if done < state.last {
            let last = state.last;
            state.retired.push_back((last, thing));
        } else {
            garbage._things.push(thing);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use notvm_mtl::fake::{Call, Fake};

    use super::*;
    use crate::memory::Uploads;
    use crate::sync::Fence;
    use crate::Error;

    struct Setup {
        gpu: Arc<Fake>,
        uploads: Uploads<Fake>,
        queue: Queue<Fake>,
    }

    fn setup() -> Setup {
        let gpu = Arc::new(Fake::new());
        let memory = Arc::new(Memory::new(gpu.clone()));
        let queue = Queue::new(gpu.clone(), memory.clone()).unwrap();
        Setup { gpu, uploads: Uploads::new(memory), queue }
    }

    impl Setup {
        /// A frame that says `tag`.
        fn work(&self, tag: u64) -> Vec<Encoded<Fake>> {
            let mut frame = self.queue.frame().unwrap();
            frame.begin().unwrap();
            frame.set_address(notvm_mtl::api::Stages::Both, 0, tag);
            frame.end().unwrap();
            vec![Encoded { frame, uploads: self.uploads.writer(), keep: Vec::new() }]
        }
    }

    /// Says when it is dropped.
    struct Flag(Arc<AtomicBool>);

    impl Drop for Flag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    fn flag() -> (Box<Flag>, Arc<AtomicBool>) {
        let dropped = Arc::new(AtomicBool::new(false));
        (Box::new(Flag(dropped.clone())), dropped)
    }

    fn tags(log: &[Call]) -> Vec<u64> {
        log.iter().filter_map(|call| if let Call::SetAddress(_, _, tag) = call { Some(*tag) } else { None }).collect()
    }

    #[test]
    fn submits_overlap_and_what_is_retired_waits_for_them() {
        let setup = setup();
        setup.gpu.hold(true);
        assert_eq!(setup.queue.submit(setup.work(1)), Ok(1));
        let (thing, dropped) = flag();
        setup.queue.retire(thing);
        assert_eq!(setup.queue.submit(setup.work(2)), Ok(2));
        assert_eq!(setup.queue.completed(), Ok(0));
        assert_eq!(setup.queue.wait(1, 1000), Ok(false));
        assert!(!dropped.load(Ordering::SeqCst));
        setup.gpu.hold(false);
        assert_eq!(setup.queue.wait(2, 1_000_000_000), Ok(true));
        assert!(dropped.load(Ordering::SeqCst));
        assert_eq!(lock(&setup.queue.state).frames.len(), 2);
        // With nothing in flight it goes at once.
        let (thing, dropped) = flag();
        setup.queue.retire(thing);
        assert!(dropped.load(Ordering::SeqCst));
    }

    #[test]
    fn ten_thousand_submits_from_four_threads_finish_in_order() {
        for hold in [false, true] {
            let setup = setup();
            setup.gpu.hold(hold);
            let made = std::thread::scope(|scope| {
                let threads: Vec<_> = (0..4u64)
                    .map(|thread| {
                        let setup = &setup;
                        scope.spawn(move || {
                            let mut last = 0;
                            let mut made = Vec::new();
                            for i in 0..2500 {
                                let tag = thread << 32 | i;
                                let number = setup.queue.submit(setup.work(tag)).unwrap();
                                assert!(number > last);
                                last = number;
                                made.push((number, tag));
                            }
                            made
                        })
                    })
                    .collect();
                threads.into_iter().flat_map(|thread| thread.join().unwrap()).collect::<Vec<_>>()
            });
            if hold {
                assert_eq!(setup.queue.completed(), Ok(0));
                setup.gpu.hold(false);
            }
            setup.queue.wait_idle().unwrap();
            assert_eq!(setup.queue.completed(), Ok(10_000));
            let mut made = made;
            made.sort_unstable();
            assert!(made.iter().map(|&(number, _)| number).eq(1..=10_000));
            let in_order: Vec<_> = made.iter().map(|&(_, tag)| tag).collect();
            assert_eq!(tags(&setup.gpu.log()), in_order);
            assert!(lock(&setup.queue.state).flight.is_empty());
        }
    }

    #[test]
    fn an_ordered_submit_begins_with_a_barrier() {
        let setup = setup();
        setup.queue.submit(setup.work(1)).unwrap();
        setup.queue.order();
        setup.queue.submit(setup.work(2)).unwrap();
        setup.queue.submit(setup.work(3)).unwrap();
        let [one, two, three] = [1, 2, 3].map(|tag| Call::SetAddress(notvm_mtl::api::Stages::Both, 0, tag));
        assert_eq!(setup.gpu.log(), [one, Call::Barrier, two, three]);
    }

    #[test]
    fn a_loss_wakes_who_waits_and_nothing_hangs() {
        let setup = setup();
        setup.gpu.hold(true);
        setup.queue.submit(setup.work(1)).unwrap();
        let (thing, dropped) = flag();
        setup.queue.retire(thing);
        let (submitted, never) = (Fence::new(false), Fence::new(false));
        submitted.submitted(1);
        std::thread::scope(|scope| {
            let number = scope.spawn(|| setup.queue.wait(1, u64::MAX));
            let fence = scope.spawn(|| submitted.wait(&setup.queue, u64::MAX));
            let other = scope.spawn(|| never.wait(&setup.queue, u64::MAX));
            let idle = scope.spawn(|| setup.queue.wait_idle());
            std::thread::sleep(Duration::from_millis(20));
            setup.gpu.lose();
            assert!(matches!(number.join().unwrap(), Err(Error::Lost(_))));
            assert!(matches!(fence.join().unwrap(), Err(Error::Lost(_))));
            assert!(matches!(other.join().unwrap(), Err(Error::Lost(_))));
            assert!(matches!(idle.join().unwrap(), Err(Error::Lost(_))));
        });
        assert!(matches!(setup.queue.completed(), Err(Error::Lost(_))));
        assert!(matches!(setup.queue.frame(), Err(Error::Lost(_))));
        assert!(matches!(setup.queue.submit(Vec::new()), Err(Error::Lost(_))));
        assert!(dropped.load(Ordering::SeqCst));
        let (thing, dropped) = flag();
        setup.queue.retire(thing);
        assert!(dropped.load(Ordering::SeqCst));
    }
}
