//! What can be asked of a running machine, by `notvm ctl` and the app.

use crate::{answer, control, in_turn, point, press_power_button, push_steps, restore_terminal};
use crate::{shot, snapshot, stick, suspend, touch, type_strokes, write_whole};
use notvm_core::fb::Framebuffer;
use notvm_core::machine::Machine;
use notvm_core::mem;
use notvm_devices::usb_fingerprint::Finger;
use notvm_net::helper::Helper;
use notvm_net::nat::Nat;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;

/// What is needed to write the running machine down.
pub(crate) struct Suspender {
    pub(crate) disk: std::path::PathBuf,
    pub(crate) shape: suspend::Shape,
    /// The hardware revision the machine is shown.
    pub(crate) hardware: u32,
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
            suspend::write(&self.disk, &self.shape, self.hardware, processors, &machine.bus, memories)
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
                suspend::write_after(to, &self.shape, self.hardware, processors, &machine.bus, memories, prepare)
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

/// What the machine's network and disks offer that `notvm ctl` can use.
pub(crate) struct Offers {
    pub(crate) helper: Option<Helper>,
    pub(crate) nat: Option<Nat>,
    pub(crate) cable: Option<notvm_devices::e1000::Cable>,
    /// The machine's NVMe disks, which are not to be attached a second time as USB drives.
    pub(crate) own_disks: Vec<std::path::PathBuf>,
    /// The drive images the machine was started with.
    pub(crate) drives: Vec<std::path::PathBuf>,
    /// The fingerprint reader's fingers, with `--fingerprint`.
    pub(crate) finger: Option<Finger>,
    /// The second disk is encrypted and the first is not, so the memory would be written to a file in the clear.
    pub(crate) clear: bool,
}

/// What `notvm ctl` and the app can ask of the running machine.
pub(crate) fn actions(
    machine: &Arc<Machine>,
    screen: Option<Arc<Framebuffer>>,
    usb: Option<notvm_devices::xhci::XhciInput>,
    typing: notvm_display::Typing,
    suspender: Option<Suspender>,
    window: Option<Arc<AtomicU8>>,
    offers: Offers,
) -> control::Actions {
    let Offers { helper, nat, cable, own_disks, drives, finger, clear } = offers;
    let opened = opened_as(&drives);
    use control::Request;
    let paused = machine.clone();
    let machine = machine.clone();
    let listed = nat.clone();
    let helping = helper.clone();
    let perform = move |request| {
        let screen = || screen.as_ref().ok_or("this machine has no screen");
        let usb = || usb.as_ref().ok_or("this machine has no USB keyboard or pointer");
        let (monitor, request) = match request {
            Request::OnMonitor(monitor, request) => (monitor, *request),
            Request::Screenshot { monitor, .. } => (monitor, request),
            request => (0, request),
        };
        // The screen of the monitor asked for.
        let shown = || -> Result<Arc<Framebuffer>, &str> {
            let first = screen()?;
            match (monitor as usize).checked_sub(1) {
                None => Ok(first.clone()),
                Some(at) => first.other_monitors().get(at).cloned().ok_or("this machine has no monitor of that number"),
            }
        };
        match request {
            // Taken off above, and never one inside another.
            Request::OnMonitor(..) => return Err("that names two monitors".into()),
            Request::Immersive(on) => {
                let what = if on { notvm_display::IMMERSIVE_ON } else { notvm_display::IMMERSIVE_OFF };
                window.as_ref().ok_or("this machine has no window")?.store(what, Ordering::SeqCst);
            }
            Request::OnTop(on) => {
                let what = if on { notvm_display::ON_TOP } else { notvm_display::NOT_ON_TOP };
                window.as_ref().ok_or("this machine has no window")?.store(what, Ordering::SeqCst);
            }
            Request::LiveScreen(on) => {
                let what = if on { notvm_display::LIVE_ON } else { notvm_display::LIVE_OFF };
                window.as_ref().ok_or("this machine has no window")?.store(what, Ordering::SeqCst);
            }
            Request::CommandKey(way) => {
                let what = notvm_display::COMMAND_KEYS.iter().find(|&&(_, w)| w == way).map_or(0, |&(what, _)| what);
                window.as_ref().ok_or("this machine has no window")?.store(what, Ordering::SeqCst);
            }
            Request::Shutdown => {
                // A held system cannot hear the button.
                machine.resume();
                press_power_button();
            }
            Request::Stop => {
                machine.bus.power_down();
                restore_terminal();
                std::process::exit(0);
            }
            Request::Suspend | Request::Fork(_) if clear => {
                return Err("the second disk is encrypted and the first is not, so suspending or forking would write \
                            the memory, that disk's secrets included, to a file in the clear"
                    .into());
            }
            Request::Suspend => {
                suspender.as_ref().ok_or("a disposable machine cannot be suspended")?.suspend(&machine)?;
                // Once the answer has gone out. The machine stays held, and its disk as the file says.
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    restore_terminal();
                    std::process::exit(0);
                });
            }
            Request::Fork(to) => {
                if usb().is_ok_and(|usb| usb.writable_drives()) {
                    return Err("this machine cannot be forked while it runs with a writable USB drive".into());
                }
                suspender.as_ref().ok_or("a disposable machine cannot be forked")?.fork(&machine, &to)?;
            }
            Request::Record { path, seconds, sound } => {
                let length = seconds.map(|s| std::time::Duration::from_secs(s.into()));
                notvm_display::record::begin(shown()?, &path, length, sound)?;
            }
            Request::RecordStop => notvm_display::record::end()?,
            Request::Gamepad { state, tap } => {
                let usb = usb()?.clone();
                answer(in_turn(move || {
                    if !usb.gamepad(state) {
                        return Err("this machine has no gamepad (--gamepad)".into());
                    }
                    if tap {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        usb.gamepad(Default::default());
                    }
                    Ok(())
                }))?
            }
            Request::Attach(path) => attach(usb()?, &path, &own_disks, &opened)?,
            Request::Detach(path) => {
                detach(usb()?, &path, &opened)?;
                stick::detached(&path);
            }
            Request::UsbStick { paths, writable } => stick::make(usb()?, &stick::plan(&paths, writable)?)?,
            Request::UsbStickEject => stick::eject_all(usb()?)?,
            Request::Forward(host, guest) => {
                let nat = nat.as_ref().ok_or("this machine has no network")?;
                nat.forward(host, guest).map_err(|e| format!("cannot forward port {host}: {e}"))?;
            }
            Request::Replug => cable.as_ref().ok_or("this machine has no Intel or virtio network card")?.replug(),
            Request::Log(on) => {
                notvm_core::log::set_debug(on);
                notvm_core::debug!("ctl", "the debug log is on");
            }
            Request::Pressure(on) => notvm_core::cores::set_pressure(on),
            Request::Send(path) => {
                helper.as_ref().ok_or("this machine was not started with --helper")?.give(&path)?;
            }
            Request::Pause => machine.pause(),
            Request::Resume => machine.resume(),
            Request::Resize(width, height) => {
                if !shown()?.resize(width, height) {
                    return Err("this machine's screen cannot change size".into());
                }
            }
            Request::Type(text) => {
                let usb = usb()?.clone();
                let (strokes, skipped) = typing.keystrokes(&text);
                if skipped > 0 {
                    let layout = typing.layout.name();
                    let hint = if typing.unicode { "" } else { " (--unicode-input types them by code)" };
                    return Err(format!(
                        "{skipped} characters are not on the {layout} layout{hint}; nothing was typed"
                    ));
                }
                in_turn(move || type_strokes(&usb, &strokes));
            }
            Request::Key(chord) => {
                let usb = usb()?.clone();
                let keys = typing.chord(&chord).ok_or("no such key")?;
                answer(in_turn(move || {
                    keys.iter().for_each(|&key| usb.key(key, true));
                    keys.iter().rev().for_each(|&key| usb.key(key, false));
                    Ok(())
                }))?
            }
            Request::Move { x, y } => {
                shown()?;
                let (screen, usb, monitor) = (screen()?.clone(), usb()?.clone(), monitor as usize);
                answer(in_turn(move || point(&screen, monitor, &usb, (x, y), 0, 0)))?
            }
            Request::Click { x, y, button, count } => {
                shown()?;
                let (screen, usb, monitor) = (screen()?.clone(), usb()?.clone(), monitor as usize);
                answer(in_turn(move || point(&screen, monitor, &usb, (x, y), button, count)))?
            }
            Request::Push { dx, dy } => {
                let usb = usb()?.clone();
                answer(in_turn(move || {
                    if !usb.absolute() {
                        return Err("only a tablet has a mouse beside it to push with (--pointer tablet)".into());
                    }
                    push_steps(dx, dy).for_each(|(x, y)| usb.push(x, y));
                    Ok(())
                }))?
            }
            Request::Finger(matched) => {
                let finger = finger.as_ref().ok_or("this machine has no fingerprint reader (--fingerprint)")?;
                finger.touch(matched, notvm_devices::usb_fingerprint::ASK_WAIT)?;
            }
            Request::Touch(touch) => {
                let usb = usb()?.clone();
                answer(in_turn(move || {
                    if !usb.has_touchpad() {
                        return Err("this machine has no touchpad (--pointer touchpad)".into());
                    }
                    for frame in touch.frames() {
                        usb.touchpad(&frame.fingers, frame.button);
                        std::thread::sleep(std::time::Duration::from_millis(touch::FRAME_MS * frame.frames));
                    }
                    Ok(())
                }))?
            }
            Request::Screenshot { path, width, .. } => {
                let picture = shown()?.picture_within(width.unwrap_or(u32::MAX));
                shot::keep(&path, &picture, |png| write_whole(&path, png))
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            }
        }
        Ok(())
    };
    control::Actions {
        perform: Box::new(perform),
        paused: Box::new(move || paused.paused()),
        ports: Box::new(move || listed.as_ref().map(Nat::forwards).unwrap_or_default()),
        helper: Box::new(move || helping.as_ref().map(Helper::answering)),
    }
}

/// The volume and number of the file each drive was made from, by the name it was opened as: the file at that name
/// may be renamed or replaced while the drive is in.
type Opened = std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, (u64, u64)>>;

fn file_at(path: &std::path::Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).map(|m| (m.dev(), m.ino()))
}

/// A drive's name as it is remembered: in full, as `notvm ctl` sends it, however it was typed.
fn name_of(path: &std::path::Path) -> std::path::PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

/// What is known of the drives of a machine that has just opened `images`.
fn opened_as(images: &[std::path::PathBuf]) -> Opened {
    Opened::new(images.iter().filter_map(|path| Some((name_of(path), file_at(path).ok()?))).collect())
}

/// Plug the drive image at `path` into the running machine.
fn attach(
    usb: &notvm_devices::xhci::XhciInput,
    path: &std::path::Path,
    own_disks: &[std::path::PathBuf],
    opened: &Opened,
) -> Result<(), String> {
    let wanted = file_at(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if own_disks.iter().any(|disk| file_at(disk).is_ok_and(|disk| disk == wanted)) {
        return Err("that is one of this machine's own disks".into());
    }
    if suspend::file_of(path).exists() {
        return Err(format!("{} is the disk of a suspended machine, which writing to it would spoil", path.display()));
    }
    // Said before the image is opened: its own lock on the file would read as another program's.
    if usb.is_attached(wanted.0, wanted.1) {
        return Err("that file is already attached".into());
    }
    let mut opened = opened.lock().unwrap();
    // Its name is all there is to eject the other one by, should its file be gone.
    if opened.get(&name_of(path)).is_some_and(|&(volume, file)| usb.is_attached(volume, file)) {
        return Err("another drive was attached by that name; eject it first".into());
    }
    let drive = notvm_devices::usb_disk::UsbDisk::open(path).map_err(|e| e.to_string())?;
    usb.plug(Arc::new(drive))?;
    opened.insert(name_of(path), wanted);
    Ok(())
}

/// Pull out the drive made from the image at `path`.
fn detach(usb: &notvm_devices::xhci::XhciInput, path: &std::path::Path, opened: &Opened) -> Result<(), String> {
    let named = file_at(path);
    let (volume, file) = match named {
        Ok((volume, file)) if usb.is_attached(volume, file) => (volume, file),
        _ => match opened.lock().unwrap().get(&name_of(path)) {
            Some(&was) => was,
            None => named.map_err(|e| format!("{}: {e}", path.display()))?,
        },
    };
    usb.unplug(volume, file)
}

#[cfg(test)]
mod hotplug_tests {
    use super::{attach, detach, opened_as};
    use notvm_devices::xhci::Xhci;
    use std::sync::Arc;

    #[test]
    fn a_drive_named_from_the_folder_it_was_started_in_is_known_by_its_full_name() {
        // Tests run in the crate's folder.
        let opened = opened_as(&["Cargo.toml".into()]);
        let full = std::env::current_dir().unwrap().join("Cargo.toml");
        assert!(opened.lock().unwrap().contains_key(&full));
    }

    #[test]
    fn only_a_free_image_of_the_right_kind_is_attached() {
        let dir = std::env::temp_dir().join(format!("notvm-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ram = Arc::new(notvm_core::mem::GuestRam::new(0x4000_0000, 1 << 16));
        let (_xhci, usb) = Xhci::with_irq(ram, Box::new(|_| {}));
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let own = [file("disk.img", &[0; 4096])];
        let (stick, qcow, asleep) =
            (file("stick.img", &[0; 4096]), file("foreign.img", b"QFI\xfb\0\0\0\x03"), file("asleep.img", &[0; 4096]));
        file("asleep.img.suspend", b"memory");
        std::os::unix::fs::symlink(&own[0], dir.join("link.img")).unwrap();
        let opened = opened_as(&[]);
        let refused = |path: &std::path::Path| attach(&usb, path, &own, &opened).unwrap_err();
        assert!(refused(&own[0]).contains("own disks"));
        assert!(refused(&dir.join("link.img")).contains("own disks"));
        assert!(refused(&qcow).contains("qcow2"));
        assert!(refused(&asleep).contains("suspended"));
        assert!(refused(&dir).contains("not a file"));
        assert!(!refused(&dir.join("not-there.img")).is_empty());
        attach(&usb, &stick, &own, &opened).unwrap();
        assert!(refused(&stick).contains("already attached") && usb.writable_drives());
        detach(&usb, &stick, &opened).unwrap();
        assert!(detach(&usb, &stick, &opened).unwrap_err().contains("not attached"));
        // Let go of at once, and so free to be attached again. A program another test is starting holds a copy of the
        // open file, and its lock with it, for a moment.
        let free = (0..500).any(|_| {
            attach(&usb, &stick, &own, &opened).is_ok() || {
                std::thread::sleep(std::time::Duration::from_millis(10));
                false
            }
        });
        assert!(free);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_drive_whose_file_is_moved_or_replaced_is_still_ejected() {
        let dir = std::env::temp_dir().join(format!("notvm-moved-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ram = Arc::new(notvm_core::mem::GuestRam::new(0x4000_0000, 1 << 16));
        let (_xhci, usb) = Xhci::with_irq(ram, Box::new(|_| {}));
        let (stick, moved) = (dir.join("stick.img"), dir.join("moved.img"));
        std::fs::write(&stick, [0; 4096]).unwrap();
        let opened = opened_as(&[]);
        attach(&usb, &stick, &[], &opened).unwrap();
        std::fs::rename(&stick, &moved).unwrap();
        detach(&usb, &stick, &opened).unwrap();
        assert!(!usb.writable_drives());

        // One the machine was started with, with another file now at its name.
        std::fs::write(&stick, [0; 4096]).unwrap();
        attach(&usb, &stick, &[], &opened).unwrap();
        let started = opened_as(std::slice::from_ref(&stick));
        std::fs::rename(&stick, &moved).unwrap();
        std::fs::write(&stick, [0; 4096]).unwrap();
        assert!(attach(&usb, &stick, &[], &opened).unwrap_err().contains("eject it first"));
        detach(&usb, &stick, &started).unwrap();
        assert!(!usb.writable_drives());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
