//! What wakes the thread that runs commands: work from the guest's processors, and the renderer process when a fence
//! of Vulkan's is passed. The two come by different ways, a channel and a pipe, and a thread can sleep in only one,
//! so whoever adds work writes to the pipe too when the thread sleeps there.
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::sync::atomic::{fence, AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, SendError, Sender, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

struct Pipe {
    read: File,
    write: File,
    /// The thread sleeps on the pipe, or is about to.
    asleep: AtomicBool,
}

/// The side that gives work.
pub(super) struct Bell<T> {
    work: Sender<T>,
    pipe: Option<Arc<Pipe>>,
}

/// The side that waits for it.
pub(super) struct Listener<T> {
    work: Receiver<T>,
    pipe: Option<Arc<Pipe>>,
}

pub(super) fn doorbell<T>() -> (Bell<T>, Listener<T>) {
    let (sender, receiver) = channel();
    let pipe = Pipe::new().map(Arc::new);
    (Bell { work: sender, pipe: pipe.clone() }, Listener { work: receiver, pipe })
}

impl Pipe {
    fn new() -> Option<Pipe> {
        let mut ends = [0; 2];
        // SAFETY: two descriptors are written, which are then owned here alone. Neither blocks, and neither is left to
        // the programs this one starts; the renderer process is sent the one it is to write to.
        unsafe {
            if libc::pipe(ends.as_mut_ptr()) != 0 {
                return None;
            }
            let (read, write) = (File::from_raw_fd(ends[0]), File::from_raw_fd(ends[1]));
            for end in ends {
                if libc::fcntl(end, libc::F_SETFL, libc::O_NONBLOCK) != 0
                    || libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC) != 0
                {
                    return None;
                }
            }
            Some(Pipe { read, write, asleep: AtomicBool::new(false) })
        }
    }
}

impl<T> Bell<T> {
    pub(super) fn send(&self, work: T) -> Result<(), SendError<T>> {
        self.work.send(work)?;
        self.ring();
        Ok(())
    }

    fn ring(&self) {
        let Some(pipe) = &self.pipe else { return };
        // Against the one in `sleep`: either the thread sees the work, or this sees that it sleeps.
        fence(Ordering::SeqCst);
        if pipe.asleep.swap(false, Ordering::SeqCst) {
            // A full pipe wakes as well.
            let _ = (&pipe.write).write(&[1]);
        }
    }
}

impl<T> Drop for Bell<T> {
    fn drop(&mut self) {
        // The thread is to see that there will be no more work, which it can only once this sender is gone.
        self.work = channel().0;
        self.ring();
    }
}

impl<T> Listener<T> {
    /// What the renderer is to write to when a fence is passed, if there is a pipe. Open as long as this is.
    pub(super) fn descriptor(&self) -> Option<RawFd> {
        self.pipe.as_ref().map(|pipe| pipe.write.as_raw_fd())
    }

    pub(super) fn recv(&self) -> Result<T, RecvTimeoutError> {
        self.work.recv().map_err(|_| RecvTimeoutError::Disconnected)
    }

    pub(super) fn try_recv(&self) -> Result<T, TryRecvError> {
        self.work.try_recv()
    }

    pub(super) fn recv_timeout(&self, limit: Duration) -> Result<T, RecvTimeoutError> {
        self.work.recv_timeout(limit)
    }

    /// Wait for work, for something written to the pipe, or for `limit`. `Timeout` whenever it slept: what was written
    /// is forgotten here, so the caller must look at the fences before it takes the work that may have come too.
    pub(super) fn sleep(&self, limit: Duration) -> Result<T, RecvTimeoutError> {
        let Some(pipe) = &self.pipe else { return self.recv_timeout(limit) };
        pipe.asleep.store(true, Ordering::SeqCst);
        fence(Ordering::SeqCst);
        let work = self.work.try_recv();
        if matches!(work, Err(TryRecvError::Empty)) {
            let mut one = libc::pollfd { fd: pipe.read.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            let limit = limit.as_millis().clamp(1, 1000) as libc::c_int;
            // SAFETY: one descriptor, open as long as the pipe is.
            if unsafe { libc::poll(&mut one, 1, limit) } > 0 {
                // Until it is empty: a renderer that writes faster than this reads would only be read more.
                let mut written = [0; 512];
                while (&pipe.read).read(&mut written).is_ok_and(|n| n == written.len()) {}
            }
        }
        pipe.asleep.store(false, Ordering::SeqCst);
        work.map_err(|e| match e {
            TryRecvError::Empty => RecvTimeoutError::Timeout,
            TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
        })
    }

    #[cfg(test)]
    pub(super) fn try_iter(&self) -> std::sync::mpsc::TryIter<'_, T> {
        self.work.try_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const LONG: Duration = Duration::from_millis(900);

    #[test]
    fn work_and_fences_wake_the_thread_and_nothing_else_does() {
        let (bell, listener) = doorbell::<u32>();
        let start = Instant::now();
        assert_eq!(listener.sleep(Duration::from_millis(30)), Err(RecvTimeoutError::Timeout));
        assert!(start.elapsed() >= Duration::from_millis(25));

        // Work that is there already, and work that comes.
        bell.send(1).unwrap();
        assert_eq!(listener.sleep(LONG), Ok(1));
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(30));
                bell.send(2).unwrap();
            });
            let start = Instant::now();
            assert_eq!(listener.sleep(LONG), Err(RecvTimeoutError::Timeout), "the fences come first");
            assert_eq!(listener.sleep(LONG), Ok(2));
            assert!(start.elapsed() < LONG / 2);
        });

        // What the renderer writes, many times over, wakes once.
        let fd = listener.descriptor().unwrap();
        for _ in 0..20_000 {
            // SAFETY: eight bytes to a descriptor that is open and does not block.
            unsafe { libc::write(fd, [1u64].as_ptr().cast(), 8) };
        }
        let start = Instant::now();
        assert_eq!(listener.sleep(LONG), Err(RecvTimeoutError::Timeout));
        assert!(start.elapsed() < LONG / 2);
        let start = Instant::now();
        assert_eq!(listener.sleep(Duration::from_millis(30)), Err(RecvTimeoutError::Timeout));
        assert!(start.elapsed() >= Duration::from_millis(25), "the pipe was emptied");
    }

    #[test]
    fn the_end_of_the_adapter_wakes_the_thread() {
        let (bell, listener) = doorbell::<u32>();
        let waiting = std::thread::spawn(move || {
            let start = Instant::now();
            let _ = listener.sleep(LONG);
            (listener.sleep(LONG), start.elapsed())
        });
        std::thread::sleep(Duration::from_millis(50));
        drop(bell);
        let (ended, after) = waiting.join().unwrap();
        assert_eq!(ended, Err(RecvTimeoutError::Disconnected));
        assert!(after < LONG / 2, "{after:?}");
    }

    /// Each piece of work is waited for before the next is given, so one that wakes nobody would take the whole wait.
    #[test]
    fn no_work_is_slept_through() {
        let (bell, listener) = doorbell::<u32>();
        let (answer, answered) = channel();
        std::thread::spawn(move || loop {
            match listener.sleep(Duration::from_secs(1)) {
                Ok(work) => answer.send(work).unwrap(),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        });
        let start = Instant::now();
        for i in 0..20_000 {
            bell.send(i).unwrap();
            assert_eq!(answered.recv_timeout(Duration::from_secs(5)), Ok(i));
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    }
}
