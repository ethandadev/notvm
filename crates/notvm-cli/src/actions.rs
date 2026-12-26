//! What can be asked of a running machine, by `notvm ctl` and the app.

use crate::{snapshot, suspend};
use notvm_core::fb::Framebuffer;
use notvm_core::machine::Machine;
use notvm_core::mem;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// What is needed to write the running machine down.
pub(crate) struct Suspender {
    pub(crate) disk: std::path::PathBuf,
    pub(crate) shape: suspend::Shape,
    pub(crate) ram: Arc<mem::GuestRam>,
    pub(crate) screen: Option<Arc<Framebuffer>>,
    /// Set while the machine is being written down, and from then on if it was.
    pub(crate) busy: AtomicBool,
    /// Why this machine cannot be copied while it runs, if it cannot.
    pub(crate) unforkable: Option<&'static str>,
}

impl Suspender {
    /// Stop the machine and write it to its file. On failure it carries on as it was.
    pub(crate) fn suspend(&self, machine: &Machine) -> Result<(), String> {
        // Each request has its own thread. A second one must not reach the code below, whose answer to a failure is
        // to set the machine running again, under the feet of the first.
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err("the machine is already being suspended".into());
        }
        notvm_core::debug!("suspend", "saving");
        let began = std::time::Instant::now();
        let done = self.write_down(machine, |processors, memories| {
            suspend::write(&self.disk, &self.shape, processors, &machine.bus, memories)
        });
        match &done {
            Ok(()) => notvm_core::debug!("suspend", "saved in {} ms", began.elapsed().as_millis()),
            // What went wrong may name the file beside the disk.
            Err(e) => {
                notvm_core::debug!("suspend", "not saved: {}", e.replace(&self.disk.display().to_string(), "<disk>"))
            }
        }
        if done.is_err() {
            self.busy.store(false, Ordering::SeqCst);
        }
        done
    }

    /// Hold the machine, save it as the state of a new one at `to` with a copy of its disk, and let it carry on.
    pub(crate) fn fork(&self, machine: &Machine, to: &std::path::Path) -> Result<(), String> {
        if let Some(why) = self.unforkable {
            return Err(format!("this machine cannot be forked while it runs: {why}"));
        }
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err("the machine is already being suspended".into());
        }
        let done = self.write_down(machine, |processors, memories| {
            snapshot::fork_running(&self.disk, to, |prepare| {
                suspend::write_after(to, &self.shape, processors, &machine.bus, memories, prepare)
            })
        });
        // Written or not, this machine carries on: what it does next is not in the copy.
        if done.is_ok() {
            machine.bus.thaw();
            machine.abandon_suspend();
        }
        self.busy.store(false, Ordering::SeqCst);
        done
    }

    /// Hold the machine and have `write` save it. It stays held if that works, and carries on if it does not.
    fn write_down(
        &self,
        machine: &Machine,
        write: impl FnOnce(&notvm_core::cpus::Processors, &[&[u8]]) -> Result<(), String>,
    ) -> Result<(), String> {
        let processors = match machine.suspend(&|| machine.bus.freeze()) {
            Ok(p) => p,
            Err(e) => {
                machine.bus.thaw();
                machine.abandon_suspend();
                return Err(e);
            }
        };
        // SAFETY: the processors are held and the devices frozen.
        let written = unsafe {
            let mut memories: Vec<&[u8]> = vec![self.ram.bytes()];
            memories.extend(self.screen.as_ref().map(|fb| &*fb.mem.bytes()));
            write(&processors, &memories)
        };
        if written.is_err() {
            machine.bus.thaw();
            machine.abandon_suspend();
        }
        written
    }
}
