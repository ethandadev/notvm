//! The setup screen, as the command-line program carries it out: where its settings are kept (`<disk>.setup`), how
//! they are put into the machine's options, how the boot order reaches the firmware's variables, and the stage that
//! shows the screen in the framebuffer before the guest starts. The screen's own logic and drawing are in
//! `notvm_core::setup`; `docs/setup-screen.md` is the account of the whole.

use crate::Args;
use notvm_core::boot;
use notvm_core::fb::{Framebuffer, FB_BASE};
use notvm_core::setup::uefivars::{self, Store};
use notvm_core::setup::{BootDevice, Facts, Key, Limits, Nic, Screen, Settings, Step};
use notvm_devices::sealed;
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What is added to a disk's name for the file the setup screen keeps its settings in.
pub const ENDING: &str = ".setup";

/// What the setup screen has set, which is kept in `<disk>.setup`: one `name = value` a line, as a machine's file is
/// (see `config.rs`). A setting that is not there is not changed by the screen: the command line or the app decides.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    pub cpus: Option<u32>,
    pub mem: Option<u32>,
    pub secure_boot: Option<bool>,
    pub tpm: Option<bool>,
    pub nic: Option<Nic>,
    pub usb_display: Option<bool>,
    pub boot_order: Option<[BootDevice; 3]>,
    pub boot_once: Option<BootDevice>,
    pub delay: Option<u32>,
}

fn value_of(text: &str) -> Result<String, String> {
    let text = text.trim();
    match text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        Some(inner) if !inner.contains(['"', '\\']) => Ok(inner.to_string()),
        Some(_) => Err(format!("quotes and backslashes are not supported inside {text}")),
        None if !text.is_empty() && !text.contains('"') => Ok(text.to_string()),
        None => Err(format!("{text:?} is not a value")),
    }
}

impl Saved {
    pub fn parse(text: &str) -> Result<Saved, String> {
        let mut saved = Saved::default();
        for (number, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let at = |e: String| format!("line {}: {e}", number + 1);
            let (name, value) = line.split_once('=').ok_or_else(|| at("expected name = value".into()))?;
            let (name, value) = (name.trim(), value.trim());
            let number =
                |what: &str| value_of(value).and_then(|v| v.parse::<u32>().map_err(|_| format!("{what} is a number")));
            let flag = || match value {
                "true" => Ok(true),
                "false" => Ok(false),
                _ => Err(format!("{name} is true or false")),
            };
            let device =
                |word: &str| BootDevice::from_word(word).ok_or_else(|| format!("{word:?} is not disk, usb or net"));
            match name {
                "cpus" => saved.cpus = Some(number("cpus").map_err(at)?).filter(|&n| n > 0),
                "mem" => saved.mem = Some(number("mem").map_err(at)?).filter(|&n| n > 0),
                "setup-delay" => saved.delay = Some(number("setup-delay").map_err(at)?),
                "secure-boot" => saved.secure_boot = Some(flag().map_err(at)?),
                "tpm" => saved.tpm = Some(flag().map_err(at)?),
                "usb-display" => saved.usb_display = Some(flag().map_err(at)?),
                "nic" => {
                    let word = value_of(value).map_err(at)?;
                    saved.nic = Some(
                        Nic::from_word(&word)
                            .ok_or_else(|| at(format!("{word:?} is not intel, usb, virtio or none")))?,
                    );
                }
                "boot-once" => {
                    saved.boot_once = Some(device(&value_of(value).map_err(at)?).map_err(at)?);
                }
                "boot-order" => {
                    let list = value
                        .strip_prefix('[')
                        .and_then(|v| v.strip_suffix(']'))
                        .ok_or_else(|| at("a list: [\"disk\", \"usb\", \"net\"]".into()))?;
                    let mut order = Vec::new();
                    for word in list.split(',').map(str::trim).filter(|w| !w.is_empty()) {
                        let d = device(&value_of(word).map_err(at)?).map_err(at)?;
                        if order.contains(&d) {
                            return Err(at(format!("{} twice", d.word())));
                        }
                        order.push(d);
                    }
                    // What is left out comes last, in the usual order.
                    for d in BootDevice::ALL {
                        if !order.contains(&d) {
                            order.push(d);
                        }
                    }
                    saved.boot_order = Some([order[0], order[1], order[2]]);
                }
                _ => return Err(at(format!("{name:?} is not a setting of the setup screen"))),
            }
        }
        Ok(saved)
    }

    /// The file's text. What is set is there, nothing else.
    pub fn render(&self) -> String {
        let mut out = String::from(
            "# Kept by the setup screen (F2 at the start of a machine with a window). These settings come after the\n\
             # command line's and the app's. Delete the file, or load the defaults in the screen, to go back to those.\n",
        );
        let mut line = |name: &str, value: String| out.push_str(&format!("{name} = {value}\n"));
        if let Some(v) = self.cpus {
            line("cpus", v.to_string());
        }
        if let Some(v) = self.mem {
            line("mem", v.to_string());
        }
        if let Some(v) = self.secure_boot {
            line("secure-boot", v.to_string());
        }
        if let Some(v) = self.tpm {
            line("tpm", v.to_string());
        }
        if let Some(v) = self.nic {
            line("nic", format!("\"{}\"", v.word()));
        }
        if let Some(v) = self.usb_display {
            line("usb-display", v.to_string());
        }
        if let Some(order) = self.boot_order {
            let words: Vec<String> = order.iter().map(|d| format!("\"{}\"", d.word())).collect();
            line("boot-order", format!("[{}]", words.join(", ")));
        }
        if let Some(v) = self.boot_once {
            line("boot-once", format!("\"{}\"", v.word()));
        }
        if let Some(v) = self.delay {
            line("setup-delay", v.to_string());
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        *self == Saved::default()
    }

    /// Put what is set into the machine's options.
    pub fn apply(&self, args: &mut Args) {
        if let Some(cpus) = self.cpus {
            args.cpus = cpus;
            args.cpus_given = true;
        }
        if let Some(mem) = self.mem {
            args.mem_mb = mem as usize;
            args.mem_given = true;
            if args.profile.laptop.is_some() {
                args.profile.ram_bytes = (mem as u64) << 20;
            }
        }
        if let Some(on) = self.secure_boot {
            args.secure_boot = on;
        }
        if let Some(on) = self.tpm {
            args.tpm = on;
        }
        // A machine that hides it is virtual has the USB adapter whatever is asked: it is part of how.
        if let (Some(nic), None) = (self.nic, args.stealth) {
            args.net = nic != Nic::None;
            args.usb_nic = nic == Nic::Usb;
            args.virtio_nic = nic == Nic::Virtio;
        }
        if let Some(on) = self.usb_display {
            args.no_usb_display = !on;
        }
    }

    /// A short line saying what the file changes, for the console.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(v) = self.cpus {
            parts.push(format!("{v} processors"));
        }
        if let Some(v) = self.mem {
            parts.push(format!("{v} MiB"));
        }
        if let Some(v) = self.secure_boot {
            parts.push(format!("Secure Boot {}", if v { "on" } else { "off" }));
        }
        if let Some(v) = self.tpm {
            parts.push(format!("TPM {}", if v { "on" } else { "off" }));
        }
        if let Some(v) = self.nic {
            parts.push(format!("network {}", v.word()));
        }
        if let Some(v) = self.usb_display {
            parts.push(format!("USB display {}", if v { "on" } else { "off" }));
        }
        if let Some(order) = self.boot_order {
            parts.push(format!("boot {}", order.iter().map(|d| d.word()).collect::<Vec<_>>().join(" > ")));
        }
        if let Some(v) = self.boot_once {
            parts.push(format!("boot once from {}", v.word()));
        }
        if let Some(v) = self.delay {
            parts.push(format!("prompt {v} s"));
        }
        parts.join(", ")
    }
}

pub fn path_of(disk: &str) -> PathBuf {
    format!("{disk}{ENDING}").into()
}

/// What the setup screen kept for `disk`: nothing if there is no file, and, with a word on the console, nothing if
/// the file cannot be understood (a machine that does not start for a typo would be worse).
pub fn load(disk: &str) -> Saved {
    let path = path_of(disk);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Saved::default(),
        Err(e) => {
            eprintln!("notvm: cannot read {}: {e}; its settings are left out", path.display());
            return Saved::default();
        }
    };
    Saved::parse(&text).unwrap_or_else(|e| {
        eprintln!("notvm: {}: {e}; its settings are left out", path.display());
        Saved::default()
    })
}

/// Keep `saved` for `disk`: the file is replaced in one step, and removed if there is nothing in it.
pub fn store(disk: &str, saved: &Saved) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = path_of(disk);
    if saved.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let mut temporary = path.clone().into_os_string();
    temporary.push(".new");
    let temporary = PathBuf::from(temporary);
    let _ = std::fs::remove_file(&temporary);
    let mut file = File::options().write(true).create_new(true).mode(0o600).open(&temporary)?;
    io::Write::write_all(&mut file, saved.render().as_bytes())?;
    drop(file);
    std::fs::rename(&temporary, &path)
}

/// What the machine is made with before the setup screen's settings, as the screen shows it. The boot order is the
/// firmware's own until the person sets one.
pub fn settings_of(args: &Args) -> Settings {
    Settings {
        cpus: args.cpus,
        mem_mb: args.mem_mb as u32,
        secure_boot: args.secure_boot,
        tpm: args.tpm,
        nic: if !args.net {
            Nic::None
        } else if args.usb_nic {
            Nic::Usb
        } else if args.virtio_nic {
            Nic::Virtio
        } else {
            Nic::Intel
        },
        usb_display: !args.no_usb_display,
        boot_order: BootDevice::ALL,
        boot_set: false,
        boot_once: None,
        prompt_seconds: 2,
    }
}

/// What to keep so that the machine has `new` when the command line gives `base`: only what differs from it.
pub fn merge(base: &Settings, new: &Settings) -> Saved {
    let differs = |same: bool| !same;
    Saved {
        cpus: differs(new.cpus == base.cpus).then_some(new.cpus),
        mem: differs(new.mem_mb == base.mem_mb).then_some(new.mem_mb),
        secure_boot: differs(new.secure_boot == base.secure_boot).then_some(new.secure_boot),
        tpm: differs(new.tpm == base.tpm).then_some(new.tpm),
        nic: differs(new.nic == base.nic).then_some(new.nic),
        usb_display: differs(new.usb_display == base.usb_display).then_some(new.usb_display),
        boot_order: new.boot_set.then_some(new.boot_order),
        boot_once: new.boot_once,
        delay: differs(new.prompt_seconds == base.prompt_seconds).then_some(new.prompt_seconds),
    }
}

/// Where the firmware's variables are.
pub fn nvram_path(args: &Args) -> Option<String> {
    args.nvram.clone().or_else(|| args.disk.as_ref().map(|d| format!("{d}.nvram")))
}

/// What the firmware's variables say, for the screen: its boot entries and whether it has a platform key.
#[derive(Default)]
pub struct View {
    pub entries: Vec<uefivars::BootEntry>,
    pub platform_key: bool,
}

pub fn view_of(args: &Args) -> View {
    nvram_path(args).map(|p| view_of_path(Path::new(&p))).unwrap_or_default()
}

pub fn view_of_path(path: &Path) -> View {
    let Some(mut image) = std::fs::read(path).ok() else { return View::default() };
    match Store::open(&mut image) {
        Some(store) => {
            View { entries: uefivars::boot_entries(&store), platform_key: uefivars::has_platform_key(&store) }
        }
        None => View::default(),
    }
}

/// What was done to the firmware's variables.
#[derive(Debug, Default, PartialEq)]
pub struct Patched {
    pub order: bool,
    pub once: bool,
    pub platform_key_removed: bool,
}

/// Put the setup screen's boot order, its one-time boot device and Secure Boot being off into the variables in
/// `file` (the whole flash), before the machine uses it. A variable store that is not there, or full, is left alone,
/// with a word.
pub fn patch_nvram(file: &File, saved: &Saved) -> io::Result<Patched> {
    let mut done = Patched::default();
    if saved.boot_order.is_none() && saved.boot_once.is_none() && saved.secure_boot != Some(false) {
        return Ok(done);
    }
    // Sealed beside an encrypted disk, as the flash reads it.
    let size = boot::NVRAM_SIZE as usize;
    let key = sealed::for_contents(&sealed::flash_start(file, size)?)?;
    let (mut image, written) = match key {
        Some(key) => sealed::load_flash(file, key, size)?,
        None => {
            let mut image = vec![0u8; file.metadata()?.len() as usize];
            file.read_exact_at(&mut image, 0)?;
            (image, 0)
        }
    };
    let Some(mut store) = Store::open(&mut image) else { return Ok(done) };
    let say = |what: &str, e: String| {
        eprintln!("notvm: the setup screen's {what} could not be put into the firmware's variables: {e}")
    };
    if let Some(order) = &saved.boot_order {
        match uefivars::set_boot_order(&mut store, order) {
            Ok(changed) => done.order = changed,
            Err(e) => say("boot order", e),
        }
    }
    if let Some(device) = saved.boot_once {
        match uefivars::set_boot_next(&mut store, device) {
            Ok(set) => done.once = set,
            Err(e) => say("boot-once device", e),
        }
    }
    if saved.secure_boot == Some(false) {
        done.platform_key_removed = uefivars::remove_platform_key(&mut store);
    }
    if done != Patched::default() {
        match key {
            Some(key) => sealed::store_flash(file, key, &image, written + 1)?,
            None => file.write_all_at(&image, 0)?,
        }
    }
    Ok(done)
}

/// A boot-once device is used once: take it out of the file.
pub fn forget_boot_once(disk: &str) {
    let mut saved = load(disk);
    if saved.boot_once.take().is_some() {
        if let Err(e) = store(disk, &saved) {
            eprintln!("notvm: cannot update {}: {e}", path_of(disk).display());
        }
    }
}

/// Whether a file can be started from by what is at its start: a partition table (a PC's boot signature, which a GPT
/// disk's protective table has too) or an ISO 9660 image. Disk images that are not plain files (`.ndisk`, `.nenc`) are
/// taken to be fine: they are looked into only by the device that serves them.
pub fn looks_bootable(path: &Path) -> bool {
    let named = path.extension().is_some_and(|e| e == "ndisk" || e == "nenc");
    let Ok(file) = File::open(path) else { return true };
    if named {
        return true;
    }
    let mut first = [0u8; 512];
    if file.read_exact_at(&mut first, 0).is_ok() && first[510] == 0x55 && first[511] == 0xaa {
        return true;
    }
    let mut iso = [0u8; 5];
    file.read_exact_at(&mut iso, 0x8001).is_ok() && &iso == b"CD001"
}

/// Whether the machine has anything to start from: a disk or an image that looks bootable. A machine whose
/// firmware is not used, or that has a network to start from, is not asked.
pub fn nothing_to_boot(args: &Args) -> bool {
    let media = args.disk.iter().chain(args.second_disk.iter()).chain(args.usb_images.iter());
    !media.into_iter().any(|path| looks_bootable(Path::new(path)))
}

/// Plays a beep pattern (hertz, milliseconds; 0 hertz is a pause).
pub type BeepFn = Box<dyn Fn(&[(u32, u32)]) + Send>;
/// Keeps the settings, or says why not.
pub type KeepFn = Box<dyn Fn(&Settings) -> Result<(), String> + Send>;

/// The things the stage needs that are not the screen.
pub struct Stage {
    pub screen: Screen,
    pub fb: Arc<Framebuffer>,
    pub keys: Receiver<Key>,
    /// Plays a beep pattern, if there is a sound card to do it.
    pub beep: Option<BeepFn>,
    /// Keeps the settings (the screen's end), saying why not.
    pub keep: KeepFn,
}

/// How the stage ended.
#[derive(Debug, PartialEq)]
pub enum End {
    /// Start the machine as it is.
    Boot,
    /// The settings were kept: start the machine again with them.
    Restart,
}

/// The beep of a PC with nothing to start from: one long, two short.
pub const NO_BOOT_BEEP: [(u32, u32); 5] = [(880, 500), (0, 150), (880, 150), (0, 120), (880, 150)];

/// Make every key that comes to the guest's keyboard go to the stage instead, while `active` is set. Down strokes
/// only; the stage has no use for key repeat or release.
pub fn key_tap(sender: std::sync::mpsc::Sender<Key>, active: Arc<AtomicBool>) -> notvm_devices::xhci::KeyTap {
    Arc::new(move |usage, down| {
        if !active.load(Ordering::SeqCst) {
            return false;
        }
        if let Some(key) = Key::from_usage(usage).filter(|_| down) {
            let _ = sender.send(key);
        }
        true
    })
}

impl Stage {
    /// Write the screen into the framebuffer.
    fn show(&self, pixels: &mut Vec<u32>) {
        let (width, height) = (self.fb.width, self.fb.height);
        pixels.resize(width as usize * height as usize, 0);
        self.screen.draw(pixels, width, height);
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
        self.fb.mem.write(FB_BASE, &bytes);
    }

    fn clear(&self) {
        let blank = vec![0u8; self.fb.width as usize * self.fb.height as usize * 4];
        self.fb.mem.write(FB_BASE, &blank);
    }

    /// Show the screen until it is over. Time is counted by the clock; keys come from `keys`.
    pub fn run(mut self) -> End {
        let mut pixels = Vec::new();
        let mut last = Instant::now();
        let end = loop {
            if self.screen.take_beep() {
                if let Some(beep) = &self.beep {
                    beep(&NO_BOOT_BEEP);
                }
            }
            if self.screen.take_dirty() {
                self.show(&mut pixels);
            }
            let step = match self.keys.recv_timeout(Duration::from_millis(40)) {
                Ok(key) => self.screen.key(key),
                Err(RecvTimeoutError::Timeout) => Step::Stay,
                // Nobody can type any more: the machine starts as it is.
                Err(RecvTimeoutError::Disconnected) => Step::Boot,
            };
            let now = Instant::now();
            let ticked = self.screen.tick(now - last);
            last = now;
            match (step, ticked) {
                (Step::Restart(settings), _) => match (self.keep)(&settings) {
                    Ok(()) => break End::Restart,
                    Err(why) => self.screen.say(&format!("Cannot keep the settings: {why}")),
                },
                (Step::Boot, _) | (_, Step::Boot) => break End::Boot,
                _ => {}
            }
        };
        self.clear();
        end
    }
}

/// The settings the command line and the app give, as the screen sees them: what it goes back to, and what a
/// change is a change from.
pub fn base_for(args: &Args, view: &View) -> Settings {
    let mut base = args.setup_base.clone();
    // A machine that has enrolled its keys is in Secure Boot whatever the command line says.
    base.secure_boot |= view.platform_key;
    base
}

/// The screen for this machine.
pub fn screen_for(args: &Args, view: &View, no_boot: bool, in_setup: bool) -> Screen {
    let mut settings = settings_of(args);
    settings.secure_boot |= view.platform_key;
    let base = base_for(args, view);
    // What the firmware holds is the order that counts, until the person has set one.
    settings.boot_order = args.setup_saved.boot_order.unwrap_or_else(|| uefivars::current_order(&view.entries));
    settings.boot_set = args.setup_saved.boot_order.is_some();
    // Asked for by --setup-screen, a prompt that is off is shown for the usual two seconds.
    settings.prompt_seconds = args.setup_saved.delay.filter(|&d| d > 0 || args.setup_screen != Some(true)).unwrap_or(2);
    let hidden = args.stealth.is_some();
    let host = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
    let memory = crate::sysctl_number("hw.memsize").map_or(16384, |bytes| (bytes >> 20) as u32);
    let facts = Facts {
        model: format!("{} {}", args.profile.system_manufacturer, args.profile.product_version),
        serial: args.profile.serial_number.clone(),
        firmware: if args.firmware.is_some() { "notvm UEFI (EDK2)".into() } else { "none (direct boot)".into() },
        version: format!("notvm {}", env!("NOTVM_VERSION")),
        disk: args
            .disk
            .as_ref()
            .map(|d| Path::new(d).file_name().map_or(d.clone(), |n| n.to_string_lossy().into_owned())),
        usb_images: args.usb_images.len(),
        has_usb: args.usb,
        hidden,
        tpm_available: notvm_devices::tpm::libtpms::Libtpms::open(None, false)
            .map_or_else(|e| !e.contains("not installed"), |_| true),
        can_save: args.disk.is_some(),
        kept_in: args
            .disk
            .as_ref()
            .map(|d| path_of(d).file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()))
            .unwrap_or_default(),
        entries: view.entries.iter().map(|e| e.description.clone()).collect(),
        audio: args.audio,
    };
    let limits = Limits {
        max_cpus: host.min(notvm_core::boot::MAX_CPUS),
        max_mem_mb: (memory / 4 * 3).max(settings.mem_mb).max(notvm_core::setup::MIN_MEM_MB),
    };
    let defaults = Settings { boot_order: uefivars::current_order(&view.entries), ..base };
    Screen::new(settings, defaults, facts, limits, no_boot, in_setup)
}

#[cfg(test)]
mod tests;
