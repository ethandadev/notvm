//! Group commit: one flush of the disk to the drive for every flush the guest asked for while the one before it ran.
//!
//! A flush may be answered only once everything written before it was asked for is on the drive. A barrier (or
//! `F_FULLFSYNC`) that is already under way may have started before some of those writes were made, so it covers
//! nothing for a flush that arrives while it runs: that flush waits for the next one to start, and every other flush
//! that arrives meanwhile is answered by that same next one. However many flushes arrive at once, at most two barriers
//! run for them, one after the other, and never one for each.
use std::io;
use std::sync::{Condvar, Mutex};

#[derive(Default)]
struct State {
    /// How many barriers have started, and how many of those have finished. They run one at a time.
    started: u64,
    finished: u64,
    running: bool,
    /// The number of the last barrier that failed, and why, if one has.
    failed: Option<(u64, io::ErrorKind, String)>,
}

/// Flushes of one disk, gathered together. Each disk has its own.
#[derive(Default)]
pub struct GroupCommit {
    state: Mutex<State>,
    /// A barrier has finished.
    finished: Condvar,
}

/// Puts things right if the barrier panics: the next caller runs one.
struct Running<'a>(&'a GroupCommit, u64, Option<io::Result<()>>);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.running = false;
        state.finished = self.1;
        match self.2.take() {
            Some(Ok(())) => {}
            Some(Err(e)) => state.failed = Some((self.1, e.kind(), e.to_string())),
            None => state.failed = Some((self.1, io::ErrorKind::Other, "the flush did not finish".into())),
        }
        drop(state);
        self.0.finished.notify_all();
    }
}

impl GroupCommit {
    pub fn new() -> GroupCommit {
        GroupCommit::default()
    }

    /// Returns once a barrier that started after this was called has finished, running `barrier` for it if no other
    /// caller is. What was written before the call is then on the drive, if the barrier succeeded. An error is that
    /// of the barrier this waited for, or of a later one it saw finish; either way the caller cannot count on it.
    pub fn flush(&self, barrier: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        // The first barrier to start from now on: one already running started before what this is to cover.
        let mine = state.started + 1;
        let mut barrier = Some(barrier);
        while state.finished < mine {
            if state.running {
                state = self.finished.wait(state).unwrap();
                continue;
            }
            // None is running, so the next to start is this caller's own (or a later one, which covers it as well).
            state.started += 1;
            state.running = true;
            let number = state.started;
            drop(state);
            let mut running = Running(self, number, None);
            // Each caller starts at most one: the barrier it starts is numbered `mine` or more, which ends the wait.
            let run = barrier.take().expect("a second barrier from one caller");
            running.2 = Some(run());
            drop(running);
            state = self.state.lock().unwrap();
        }
        match &state.failed {
            Some((at, kind, why)) if *at >= mine => Err(io::Error::new(*kind, why.clone())),
            _ => Ok(()),
        }
    }

    /// How many barriers have finished.
    pub fn barriers(&self) -> u64 {
        self.state.lock().unwrap().finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{mpsc, Arc, Barrier};
    use std::time::{Duration, Instant};

    /// A drive in miniature: what has been written, and how much of it a barrier has made lasting.
    #[derive(Default)]
    struct Drive {
        written: AtomicU64,
        lasting: AtomicU64,
    }

    impl Drive {
        fn write(&self) -> u64 {
            self.written.fetch_add(1, Ordering::SeqCst) + 1
        }

        /// A barrier makes lasting what was written before it started, and nothing written while it runs.
        fn barrier(&self, takes: Duration) -> io::Result<()> {
            let upto = self.written.load(Ordering::SeqCst);
            std::thread::sleep(takes);
            self.lasting.fetch_max(upto, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn a_flush_alone_runs_its_own_barrier() {
        let commits = GroupCommit::new();
        let ran = AtomicU64::new(0);
        for n in 1..=3 {
            commits
                .flush(|| {
                    ran.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
                .unwrap();
            assert_eq!((commits.barriers(), ran.load(Ordering::SeqCst)), (n, n));
        }
    }

    /// The rule everything rests on: a barrier that had started before a flush was asked for does not answer it.
    #[test]
    fn a_flush_asked_for_while_a_barrier_runs_waits_for_the_next() {
        let commits = Arc::new(GroupCommit::new());
        let (started, release) = (mpsc::channel(), mpsc::channel::<()>());
        let first = {
            let commits = commits.clone();
            let (started, release) = (started.0, release.1);
            std::thread::spawn(move || {
                commits.flush(|| {
                    started.send(()).unwrap();
                    release.recv().unwrap();
                    Ok(())
                })
            })
        };
        started.1.recv().unwrap();
        let (answered, second_ran) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let second = {
            let (commits, answered, second_ran) = (commits.clone(), answered.clone(), second_ran.clone());
            std::thread::spawn(move || {
                let done = commits.flush(|| {
                    second_ran.store(true, Ordering::SeqCst);
                    Ok(())
                });
                answered.store(true, Ordering::SeqCst);
                done
            })
        };
        std::thread::sleep(Duration::from_millis(100));
        assert!(!answered.load(Ordering::SeqCst), "answered by a barrier that started before it");
        release.0.send(()).unwrap();
        first.join().unwrap().unwrap();
        second.join().unwrap().unwrap();
        // Its own barrier ran, after the first had finished.
        assert!(second_ran.load(Ordering::SeqCst));
        assert_eq!(commits.barriers(), 2);
    }

    /// Many flushes at once, each after a write of its own: every one is answered only once its write is lasting, and
    /// far fewer barriers run than there were flushes.
    #[test]
    fn no_flush_is_answered_before_what_was_written_before_it_lasts() {
        let (commits, drive) = (Arc::new(GroupCommit::new()), Arc::new(Drive::default()));
        let (threads, each) = (16, 25);
        let start = Arc::new(Barrier::new(threads));
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                let (commits, drive, start) = (commits.clone(), drive.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    for _ in 0..each {
                        let mine = drive.write();
                        commits.flush(|| drive.barrier(Duration::from_micros(300))).unwrap();
                        let lasting = drive.lasting.load(Ordering::SeqCst);
                        assert!(lasting >= mine, "answered with write {mine} not lasting (only {lasting} are)");
                    }
                })
            })
            .collect();
        for w in workers {
            w.join().unwrap();
        }
        let barriers = commits.barriers();
        assert!(barriers < (threads * each) as u64, "{barriers} barriers for {} flushes", threads * each);
    }

    #[test]
    fn a_barrier_that_fails_fails_the_flushes_it_was_for_and_not_later_ones() {
        let commits = GroupCommit::new();
        let failed = commits.flush(|| Err(io::Error::new(io::ErrorKind::StorageFull, "no room"))).unwrap_err();
        assert_eq!((failed.kind(), failed.to_string()), (io::ErrorKind::StorageFull, "no room".into()));
        commits.flush(|| Ok(())).unwrap();
    }

    #[test]
    fn a_barrier_that_panics_leaves_the_next_flush_to_run_one() {
        let commits = Arc::new(GroupCommit::new());
        let c = commits.clone();
        assert!(std::thread::spawn(move || c.flush(|| panic!("the drive went away"))).join().is_err());
        let ran = AtomicBool::new(false);
        commits
            .flush(|| {
                ran.store(true, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        assert!(ran.load(Ordering::SeqCst));
    }

    /// A microbenchmark on a real file: many flushes at once, each after a write, with a barrier each and grouped.
    /// It prints both; what it asserts is only that grouping runs no more barriers than there were flushes.
    #[test]
    fn many_flushes_at_once_on_a_file() {
        use crate::image::barrier;
        use std::os::unix::fs::FileExt;
        let path = std::env::temp_dir().join(format!("notvm-group-commit-{}", std::process::id()));
        let file =
            Arc::new(std::fs::File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap());
        let _ = std::fs::remove_file(&path);
        let (threads, each) = (16usize, 8usize);
        let run = |grouped: bool| {
            let commits = Arc::new(GroupCommit::new());
            let barriers = Arc::new(AtomicU64::new(0));
            let start = Arc::new(Barrier::new(threads));
            let begun = Instant::now();
            let workers: Vec<_> = (0..threads)
                .map(|t| {
                    let (file, commits, barriers, start) =
                        (file.clone(), commits.clone(), barriers.clone(), start.clone());
                    std::thread::spawn(move || {
                        start.wait();
                        for i in 0..each {
                            file.write_all_at(&[t as u8; 4096], ((t * each + i) * 4096) as u64).unwrap();
                            let once = || {
                                barriers.fetch_add(1, Ordering::Relaxed);
                                barrier(&file)
                            };
                            if grouped {
                                commits.flush(once).unwrap();
                            } else {
                                once().unwrap();
                            }
                        }
                    })
                })
                .collect();
            for w in workers {
                w.join().unwrap();
            }
            (begun.elapsed(), barriers.load(Ordering::Relaxed))
        };
        let (alone, alone_barriers) = run(false);
        let (grouped, grouped_barriers) = run(true);
        let flushes = (threads * each) as u64;
        eprintln!(
            "{flushes} flushes from {threads} threads: a barrier each {alone:?} ({alone_barriers}), grouped {grouped:?} \
             ({grouped_barriers} barriers)"
        );
        assert_eq!(alone_barriers, flushes);
        assert!(grouped_barriers <= flushes);
    }
}
