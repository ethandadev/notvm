//! The setup screen: a BIOS-style screen that notvm itself draws into the guest's framebuffer before the guest starts.
//!
//! This module is the screen's logic and its drawing, with no windows, files or devices in it: a state machine fed
//! keys ([`Screen::key`]) and time ([`Screen::tick`]), the settings it edits ([`Settings`]) and a renderer that draws
//! the screen into a buffer of pixels ([`draw`]). The command-line program does the rest: it reads the settings from
//! where they are kept, shows the screen, and keeps what was changed (see `docs/setup-screen.md`).

pub mod draw;
pub mod font;
pub mod uefivars;

use std::time::Duration;

/// What the machine starts from, as the setup screen groups the firmware's boot entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BootDevice {
    Disk,
    Usb,
    Network,
}

impl BootDevice {
    pub const ALL: [BootDevice; 3] = [BootDevice::Disk, BootDevice::Usb, BootDevice::Network];

    pub fn label(self) -> &'static str {
        match self {
            BootDevice::Disk => "Hard disk",
            BootDevice::Usb => "USB and CD images",
            BootDevice::Network => "Network",
        }
    }

    /// The word the settings file uses.
    pub fn word(self) -> &'static str {
        match self {
            BootDevice::Disk => "disk",
            BootDevice::Usb => "usb",
            BootDevice::Network => "net",
        }
    }

    pub fn from_word(word: &str) -> Option<BootDevice> {
        BootDevice::ALL.into_iter().find(|d| d.word() == word)
    }
}

/// The network adapter the machine has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nic {
    Intel,
    Usb,
    Virtio,
    None,
}

impl Nic {
    pub fn label(self) -> &'static str {
        match self {
            Nic::Intel => "Intel PCI card",
            Nic::Usb => "USB adapter",
            Nic::Virtio => "virtio PCI card",
            Nic::None => "None",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Nic::Intel => "intel",
            Nic::Usb => "usb",
            Nic::Virtio => "virtio",
            Nic::None => "none",
        }
    }

    pub fn from_word(word: &str) -> Option<Nic> {
        [Nic::Intel, Nic::Usb, Nic::Virtio, Nic::None].into_iter().find(|n| n.word() == word)
    }
}

/// What the setup screen edits. Each field is a real setting of the machine, applied at its next start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub cpus: u32,
    pub mem_mb: u32,
    pub secure_boot: bool,
    pub tpm: bool,
    pub nic: Nic,
    pub usb_display: bool,
    /// The order the firmware tries what it can start from.
    pub boot_order: [BootDevice; 3],
    /// Whether the order is the person's own, which is put into the firmware's variables at every start, or the
    /// firmware's and the system's to decide.
    pub boot_set: bool,
    /// Start from this once, at the next start only.
    pub boot_once: Option<BootDevice>,
    /// How long the prompt for this screen is shown at the start; 0 leaves the prompt out.
    pub prompt_seconds: u32,
}

/// The values the prompt's time takes.
pub const PROMPT_SECONDS: [u32; 6] = [0, 1, 2, 3, 5, 10];

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            cpus: 4,
            mem_mb: 4096,
            secure_boot: false,
            tpm: true,
            nic: Nic::Intel,
            usb_display: true,
            boot_order: BootDevice::ALL,
            boot_set: false,
            boot_once: None,
            prompt_seconds: 2,
        }
    }
}

/// What the screen says about the machine and cannot change.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub model: String,
    pub serial: String,
    pub firmware: String,
    pub version: String,
    /// The name of the disk file, if there is a disk.
    pub disk: Option<String>,
    pub usb_images: usize,
    /// The machine has USB, which the USB adapters and the keyboard need.
    pub has_usb: bool,
    /// The machine hides that it is virtual: only then does it have a USB display adapter.
    pub hidden: bool,
    /// libtpms is installed.
    pub tpm_available: bool,
    /// The settings can be kept: there is a disk, whose file they are kept beside.
    pub can_save: bool,
    /// Where they are kept, to say so.
    pub kept_in: String,
    /// The descriptions of the boot entries the firmware has, in its order.
    pub entries: Vec<String>,
    /// There is sound, so a beep is heard.
    pub audio: bool,
}

/// What this Mac and this build allow.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_cpus: u32,
    pub max_mem_mb: u32,
}

pub const MIN_MEM_MB: u32 = 512;

/// The keys the screen answers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Esc,
    Plus,
    Minus,
    PageUp,
    PageDown,
    F1,
    F2,
    F9,
    F10,
    Delete,
    Space,
}

impl Key {
    /// The key of a USB keyboard's usage code (HID usage page 7), if the screen uses it.
    pub fn from_usage(usage: u8) -> Option<Key> {
        Some(match usage {
            0x28 | 0x58 => Key::Enter,
            0x29 => Key::Esc,
            0x2c => Key::Space,
            // `=` and `+` share a key, as `-` and `_`; the keypad has its own.
            0x2d | 0x56 => Key::Minus,
            0x2e | 0x57 => Key::Plus,
            0x3a => Key::F1,
            0x3b => Key::F2,
            0x42 => Key::F9,
            0x43 => Key::F10,
            0x4b => Key::PageUp,
            0x4e => Key::PageDown,
            0x4c => Key::Delete,
            0x4f => Key::Right,
            0x50 => Key::Left,
            0x51 => Key::Down,
            0x52 => Key::Up,
            _ => return None,
        })
    }
}

/// What the person asked of the machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Carry on showing the screen.
    Stay,
    /// Start the machine as it is: the screen is over.
    Boot,
    /// Keep these settings and start the machine again with them.
    Restart(Settings),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// "Press F2 for setup", for a moment.
    Splash,
    /// The pages.
    Setup,
    /// The machine has nothing to start from.
    NoBoot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Main,
    Boot,
    Security,
    Hardware,
    Exit,
}

impl Page {
    pub const ALL: [Page; 5] = [Page::Main, Page::Boot, Page::Security, Page::Hardware, Page::Exit];

    pub fn title(self) -> &'static str {
        match self {
            Page::Main => "Main",
            Page::Boot => "Boot",
            Page::Security => "Security",
            Page::Hardware => "Hardware",
            Page::Exit => "Exit",
        }
    }

    fn index(self) -> usize {
        Page::ALL.iter().position(|&p| p == self).unwrap()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    Model,
    Serial,
    Firmware,
    Disk,
    CpusInfo,
    MemInfo,
    Prompt,
    Boot(usize),
    BootOnce,
    SecureBoot,
    Tpm,
    Cpus,
    Mem,
    UsbDisplay,
    Nic,
    SaveRestart,
    Discard,
    Defaults,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Something to read.
    Info,
    /// A setting.
    Edit,
    /// Something to carry out.
    Action,
}

/// One line of a page.
#[derive(Clone, Debug)]
pub struct Row {
    pub id: Id,
    pub label: String,
    pub value: String,
    pub kind: Kind,
    pub help: String,
}

pub struct Screen {
    mode: Mode,
    page: Page,
    /// The place among the page's rows that can be selected.
    at: usize,
    settings: Settings,
    /// The settings as they were when the screen began, to tell what was changed.
    start: Settings,
    /// What the command line, or the app, says: what loading the defaults goes back to.
    defaults: Settings,
    facts: Facts,
    limits: Limits,
    /// How long the prompt is shown.
    splash: Duration,
    elapsed: Duration,
    status: String,
    /// The sound for "no bootable device" has not been asked for yet.
    beep: bool,
    dirty: bool,
}

impl Screen {
    /// The screen of a machine whose settings are `settings` now and `defaults` as the command line has them.
    /// `no_boot` shows the missing boot device rather than the prompt.
    pub fn new(
        settings: Settings,
        defaults: Settings,
        facts: Facts,
        limits: Limits,
        no_boot: bool,
        start_in_setup: bool,
    ) -> Screen {
        let splash = Duration::from_secs(settings.prompt_seconds as u64);
        let mode = if no_boot {
            Mode::NoBoot
        } else if start_in_setup {
            Mode::Setup
        } else {
            Mode::Splash
        };
        Screen {
            mode,
            page: Page::Main,
            at: 0,
            start: settings.clone(),
            settings,
            defaults,
            facts,
            limits,
            splash,
            elapsed: Duration::ZERO,
            status: String::new(),
            beep: no_boot,
            dirty: true,
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn page(&self) -> Page {
        self.page
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn facts(&self) -> &Facts {
        &self.facts
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    /// Say something on the bottom line until a key is pressed.
    pub fn say(&mut self, text: &str) {
        self.status = text.to_string();
        self.dirty = true;
    }

    pub fn changed(&self) -> bool {
        self.settings != self.start
    }

    /// How much of the prompt's time has passed, 0 to 1.
    pub fn progress(&self) -> f64 {
        if self.splash.is_zero() {
            return 1.0;
        }
        (self.elapsed.as_secs_f64() / self.splash.as_secs_f64()).min(1.0)
    }

    /// Whether the picture has changed since it was last asked for with [`Screen::take_dirty`].
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// Whether the beep for a missing boot device is due. It is, once.
    pub fn take_beep(&mut self) -> bool {
        std::mem::take(&mut self.beep)
    }

    /// Time has passed: `by` more. The prompt ends when its time is up.
    pub fn tick(&mut self, by: Duration) -> Step {
        if self.mode != Mode::Splash {
            return Step::Stay;
        }
        let before = (self.progress() * 40.0) as u32;
        self.elapsed += by;
        if self.elapsed >= self.splash {
            return Step::Boot;
        }
        if (self.progress() * 40.0) as u32 != before {
            self.dirty = true;
        }
        Step::Stay
    }

    pub fn key(&mut self, key: Key) -> Step {
        self.dirty = true;
        match self.mode {
            Mode::Splash => match key {
                Key::F2 | Key::Delete => {
                    self.mode = Mode::Setup;
                    Step::Stay
                }
                Key::Esc | Key::Enter | Key::Space => Step::Boot,
                _ => Step::Stay,
            },
            Mode::NoBoot => match key {
                Key::F2 | Key::Delete => {
                    self.mode = Mode::Setup;
                    Step::Stay
                }
                Key::Enter => Step::Boot,
                _ => Step::Stay,
            },
            Mode::Setup => self.setup_key(key),
        }
    }

    fn setup_key(&mut self, key: Key) -> Step {
        self.status.clear();
        let count = self.selectable().len();
        match key {
            Key::Left => self.go(Page::ALL[(self.page.index() + 4) % 5]),
            Key::Right => self.go(Page::ALL[(self.page.index() + 1) % 5]),
            Key::Up => self.at = (self.at + count.max(1) - 1) % count.max(1),
            Key::Down => self.at = (self.at + 1) % count.max(1),
            Key::Plus | Key::PageUp => self.edit(1),
            Key::Minus | Key::PageDown => self.edit(-1),
            Key::Enter | Key::Space => {
                let Some(row) = self.selectable().get(self.at).cloned() else { return Step::Stay };
                match row.kind {
                    Kind::Action => return self.act(row.id),
                    Kind::Edit => self.edit(1),
                    Kind::Info => {}
                }
            }
            Key::F9 => self.load_defaults(),
            Key::F10 => return self.save(),
            Key::F1 => self.status = "Plus and minus change a value; Enter does too. F10 keeps changes.".into(),
            Key::Esc => {
                if self.changed() {
                    self.go(Page::Exit);
                } else {
                    return Step::Boot;
                }
            }
            Key::F2 | Key::Delete => {}
        }
        Step::Stay
    }

    fn go(&mut self, page: Page) {
        self.page = page;
        self.at = 0;
    }

    fn save(&mut self) -> Step {
        if !self.changed() {
            return Step::Boot;
        }
        if !self.facts.can_save {
            self.status = "This machine has no disk file to keep settings beside: they cannot be saved.".into();
            return Step::Stay;
        }
        Step::Restart(self.settings.clone())
    }

    fn load_defaults(&mut self) {
        self.settings = self.defaults.clone();
        self.status = "Default settings loaded: F10 keeps them.".into();
    }

    fn act(&mut self, id: Id) -> Step {
        match id {
            Id::SaveRestart => self.save(),
            Id::Discard => Step::Boot,
            Id::Defaults => {
                self.load_defaults();
                Step::Stay
            }
            _ => Step::Stay,
        }
    }

    /// The rows of the page that can be selected.
    pub fn selectable(&self) -> Vec<Row> {
        self.rows().into_iter().filter(|r| r.kind != Kind::Info).collect()
    }

    /// The place of the selected row among the page's selectable ones.
    pub fn selected(&self) -> usize {
        self.at
    }

    /// Change the selected row's value by one step, `direction` being 1 or -1.
    fn edit(&mut self, direction: i32) {
        let Some(row) = self.selectable().get(self.at).cloned() else { return };
        if row.kind != Kind::Edit {
            return;
        }
        let s = &mut self.settings;
        match row.id {
            Id::Cpus => s.cpus = (s.cpus as i64 + direction as i64).clamp(1, self.limits.max_cpus as i64) as u32,
            Id::Mem => {
                let step = |mb: u32| if mb < 4096 { 256 } else { 1024 };
                let mem =
                    if direction > 0 { s.mem_mb + step(s.mem_mb) } else { s.mem_mb.saturating_sub(step(s.mem_mb - 1)) };
                s.mem_mb = mem.clamp(MIN_MEM_MB, self.limits.max_mem_mb.max(MIN_MEM_MB));
            }
            Id::SecureBoot => s.secure_boot = !s.secure_boot,
            Id::Tpm => s.tpm = !s.tpm,
            Id::UsbDisplay => s.usb_display = !s.usb_display,
            Id::Nic => {
                let usable: Vec<Nic> = [Nic::Intel, Nic::Usb, Nic::Virtio, Nic::None]
                    .into_iter()
                    .filter(|n| *n != Nic::Usb || self.facts.has_usb)
                    .collect();
                let now = usable.iter().position(|n| *n == s.nic).unwrap_or(0) as i32;
                s.nic = usable[(now + direction).rem_euclid(usable.len() as i32) as usize];
            }
            Id::Prompt => {
                let now = PROMPT_SECONDS.iter().position(|&p| p == s.prompt_seconds).unwrap_or(2) as i32;
                s.prompt_seconds = PROMPT_SECONDS[(now + direction).rem_euclid(PROMPT_SECONDS.len() as i32) as usize];
            }
            Id::Boot(slot) => {
                // The device that comes next in the list changes places with the one that had this slot.
                let now = BootDevice::ALL.iter().position(|d| *d == s.boot_order[slot]).unwrap() as i32;
                let next = BootDevice::ALL[(now + direction).rem_euclid(3) as usize];
                let other = s.boot_order.iter().position(|d| *d == next).unwrap();
                s.boot_order.swap(slot, other);
                s.boot_set = true;
            }
            Id::BootOnce => {
                let all = [None, Some(BootDevice::Disk), Some(BootDevice::Usb), Some(BootDevice::Network)];
                let now = all.iter().position(|d| *d == s.boot_once).unwrap() as i32;
                s.boot_once = all[(now + direction).rem_euclid(4) as usize];
            }
            _ => {}
        }
    }

    /// Every row of the current page, those that only say something included.
    pub fn rows(&self) -> Vec<Row> {
        let s = &self.settings;
        let f = &self.facts;
        let on = |b: bool| if b { "Enabled" } else { "Disabled" }.to_string();
        let row = |id, label: &str, value: String, kind, help: &str| Row {
            id,
            label: label.to_string(),
            value,
            kind,
            help: help.to_string(),
        };
        match self.page {
            Page::Main => vec![
                row(Id::Model, "System model", f.model.clone(), Kind::Info, "The name the machine gives itself. It comes from the machine's identity (--profile)."),
                row(Id::Serial, "Serial number", f.serial.clone(), Kind::Info, "The serial number the machine gives itself, which software can read."),
                row(Id::Firmware, "Firmware", f.firmware.clone(), Kind::Info, "The UEFI firmware that starts next, after this screen."),
                row(
                    Id::Disk,
                    "Disk",
                    f.disk.clone().unwrap_or_else(|| "none attached".into()),
                    Kind::Info,
                    "The file that is the machine's disk.",
                ),
                row(Id::CpusInfo, "Processors", s.cpus.to_string(), Kind::Info, "Change them on the Hardware page."),
                row(Id::MemInfo, "Memory", mem_text(s.mem_mb), Kind::Info, "Change it on the Hardware page."),
                row(
                    Id::Prompt,
                    "Setup prompt at start",
                    if s.prompt_seconds == 0 { "Off".into() } else { format!("{} s", s.prompt_seconds) },
                    Kind::Edit,
                    "How long \"Press F2 for setup\" is shown before the machine starts. Off leaves it out, unless --setup-screen is given.",
                ),
            ],
            Page::Boot => {
                let mut rows: Vec<Row> = (0..3)
                    .map(|i| {
                        row(
                            Id::Boot(i),
                            ["1st boot device", "2nd boot device", "3rd boot device"][i],
                            s.boot_order[i].label().to_string(),
                            Kind::Edit,
                            "The order the firmware tries what it can start from. + and - change it. It is written into the firmware's boot variables at every start.",
                        )
                    })
                    .collect();
                rows.push(row(
                    Id::BootOnce,
                    "Boot once from",
                    s.boot_once.map_or("Not set".to_string(), |d| d.label().to_string()),
                    Kind::Edit,
                    "Start from this at the next start only, then go back to the order above.",
                ));
                rows.push(row(Id::Model, "", String::new(), Kind::Info, ""));
                let heading = if f.entries.is_empty() {
                    "Boot entries: none yet (the firmware makes them at the first start)".to_string()
                } else {
                    "Boot entries the firmware has now:".to_string()
                };
                rows.push(row(Id::Model, &heading, String::new(), Kind::Info, ""));
                for (i, entry) in f.entries.iter().take(5).enumerate() {
                    let shown: String = entry.chars().take(40).collect();
                    rows.push(row(Id::Model, &format!("  {}. {shown}", i + 1), String::new(), Kind::Info, ""));
                }
                rows
            }
            Page::Security => vec![
                row(
                    Id::SecureBoot,
                    "Secure Boot",
                    on(s.secure_boot),
                    Kind::Edit,
                    "Only boot loaders signed with Microsoft's keys start. Windows wants it. Off removes the platform key.",
                ),
                row(
                    Id::Tpm,
                    "Security chip (TPM 2.0)",
                    if f.tpm_available { on(s.tpm) } else { format!("{} (no libtpms)", on(s.tpm)) },
                    Kind::Edit,
                    "A TPM 2.0 for the system to seal keys in. It needs libtpms on the Mac (brew install libtpms).",
                ),
            ],
            Page::Hardware => vec![
                row(
                    Id::Cpus,
                    "Processors",
                    format!("{} (1 to {})", s.cpus, self.limits.max_cpus),
                    Kind::Edit,
                    "How many processors the machine has. The most is what this Mac gives a machine.",
                ),
                row(Id::Mem, "Memory", mem_text(s.mem_mb), Kind::Edit, "How much memory the machine has. It is taken from the Mac as the machine uses it."),
                row(
                    Id::UsbDisplay,
                    "USB display adapter",
                    if f.hidden { on(s.usb_display) } else { format!("{} (hidden mode)", on(s.usb_display)) },
                    Kind::Edit,
                    "The display adapter a machine that hides it is virtual has. A machine that does not hide it draws on the firmware's screen or --gpu.",
                ),
                if f.hidden {
                    row(
                        Id::Nic,
                        "Network adapter",
                        format!("{} (hidden mode)", s.nic.label()),
                        Kind::Info,
                        "A machine that hides it is virtual has the USB adapter, as a laptop does. It cannot be changed here.",
                    )
                } else {
                    row(
                        Id::Nic,
                        "Network adapter",
                        s.nic.label().to_string(),
                        Kind::Edit,
                        "Intel PCI card, a USB adapter (Windows has a driver for it) or none.",
                    )
                },
            ],
            Page::Exit => vec![
                row(
                    Id::SaveRestart,
                    "Save changes and restart",
                    String::new(),
                    Kind::Action,
                    if f.can_save {
                        "Keep the changes beside the disk and start the machine again with them."
                    } else {
                        "This machine has no disk file: changes cannot be kept."
                    },
                ),
                row(Id::Discard, "Discard changes and boot", String::new(), Kind::Action, "Leave the screen and start the machine as it was."),
                row(Id::Defaults, "Load default settings", String::new(), Kind::Action, "Set every value to what the command line or the app says. F10 then keeps them."),
            ],
        }
    }

    /// The text of the selected row's help.
    pub fn help(&self) -> String {
        self.selectable().get(self.at).map(|r| r.help.clone()).unwrap_or_default()
    }
}

pub fn mem_text(mb: u32) -> String {
    if mb.is_multiple_of(1024) {
        format!("{} GiB", mb / 1024)
    } else {
        format!("{mb} MiB")
    }
}

#[cfg(test)]
mod tests;
