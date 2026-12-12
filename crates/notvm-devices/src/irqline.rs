//! A level-triggered interrupt line that does not outrun the driver that has just unmasked it.
//!
//! A device on a real bus takes a microsecond or so to see a register write and raise its line again. Here both
//! happen within one trapped instruction. Windows' NVMe driver unmasks and then, a few instructions later, notes
//! that it has done so; interrupted in between, its handler believes the device still masked, leaves the line
//! raised and is entered again for ever. So a line raised just after an unmask is raised a little late.

use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_micros(60);

#[derive(Default)]
struct State {
    level: bool,
    /// Moves with every change of `level`, so that a late raise can tell that it has been overtaken.
    changes: u64,
    unmasked: Option<Instant>,
}

type Wire = Arc<dyn Fn(bool) + Send + Sync>;

pub struct Line {
    wire: Wire,
    state: Arc<Mutex<State>>,
    late: Sender<u64>,
    settle: Duration,
}

impl Line {
    pub fn new(wire: impl Fn(bool) + Send + Sync + 'static) -> Line {
        Line::with_settle(Arc::new(wire), SETTLE)
    }

    fn with_settle(wire: Wire, settle: Duration) -> Line {
        let state = Arc::new(Mutex::new(State::default()));
        let (late, due) = channel::<u64>();
        let (thread_wire, thread_state) = (wire.clone(), state.clone());
        // Ends when the line is dropped, which closes the channel.
        std::thread::spawn(move || {
            for change in due {
                std::thread::sleep(settle);
                let s = thread_state.lock().unwrap();
                if s.changes == change {
                    thread_wire(true);
                }
            }
        });
        Line { wire, state, late, settle }
    }

    /// Take the level a saved device had. The interrupt controller was saved with the wire as it was, so the wire
    /// is left alone.
    pub fn restore(&self, level: bool) {
        self.state.lock().unwrap().level = level;
    }

    /// The driver has just unmasked the interrupt.
    pub fn unmasked(&self) {
        self.state.lock().unwrap().unmasked = Some(Instant::now());
    }

    /// Whether the device wants the line raised.
    pub fn level(&self) -> bool {
        self.state.lock().unwrap().level
    }

    pub fn set(&self, level: bool) {
        let mut s = self.state.lock().unwrap();
        if s.level == level {
            return;
        }
        s.level = level;
        s.changes += 1;
        if level && s.unmasked.is_some_and(|at| at.elapsed() < self.settle) {
            let _ = self.late.send(s.changes);
        } else {
            (self.wire)(level);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recorded(settle: Duration) -> (Line, Arc<Mutex<Vec<bool>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        (Line::with_settle(Arc::new(move |level| log.lock().unwrap().push(level)), settle), seen)
    }

    #[test]
    fn follows_the_device_at_once() {
        let (line, seen) = recorded(Duration::from_secs(1));
        line.set(true);
        line.set(true);
        line.set(false);
        assert_eq!(*seen.lock().unwrap(), [true, false]);
    }

    #[test]
    fn rises_late_just_after_an_unmask() {
        let (line, seen) = recorded(Duration::from_millis(50));
        line.unmasked();
        line.set(true);
        assert!(line.level());
        assert!(seen.lock().unwrap().is_empty());
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(*seen.lock().unwrap(), [true]);
    }

    #[test]
    fn a_late_rise_is_forgotten_if_the_line_drops_first() {
        let (line, seen) = recorded(Duration::from_millis(50));
        line.unmasked();
        line.set(true);
        line.set(false);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(*seen.lock().unwrap(), [false]);
    }
}
