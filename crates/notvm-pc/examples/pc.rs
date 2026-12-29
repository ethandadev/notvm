//! Run a Linux kernel in the PC, its serial console in this terminal:
//!
//! ```text
//! cargo run --release -p notvm-pc --example pc -- KERNEL INITRAMFS [--ram MiB] [--append TEXT] [--stepper]
//!     [--disk IMAGE] [--network]
//! ```
//!
//! The guest writes to the raw disk image itself. Ctrl-] ends it.

use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use notvm_pc::{linux, map, Machine, PcMemory, Stopped};
use notvm_x86::flags::IF;
use notvm_x86::{Blocks, Engine, Stepper};

const USAGE: &str = "usage: pc KERNEL INITRAMFS [--ram MiB] [--append TEXT] [--stepper] [--disk IMAGE] [--network]";
/// Ctrl-].
const END: u8 = 0x1d;
/// How much guest time runs between two looks at the terminal, in nanoseconds.
const SLICE: u64 = 1_000_000;
/// The network card's address, one of those that nobody was given.
const MAC: [u8; 6] = [2, 0, 0, 0, 0, 1];
/// How long the network is listened to between two slices while the guest is busy, and how long at a time while it
/// sleeps, when keys are waited for too.
const MOMENT: Duration = Duration::from_micros(50);
const WHILE: Duration = Duration::from_millis(2);
const ASLEEP: &str = "the processor sleeps, no timer is set and the input has ended";

struct Options {
    kernel: String,
    initramfs: String,
    ram: usize,
    command_line: String,
    stepper: bool,
    disks: Vec<String>,
    network: bool,
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let (mut files, mut mib, mut stepper) = (Vec::new(), 512u64, false);
    let (mut disks, mut network) = (Vec::new(), false);
    let mut command_line = String::from("console=ttyS0");
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--ram" => mib = value()?.parse().map_err(|e| format!("--ram: {e}"))?,
            "--append" => command_line = format!("{command_line} {}", value()?),
            "--stepper" => stepper = true,
            "--disk" => disks.push(value()?),
            "--network" => network = true,
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}")),
            _ => files.push(arg),
        }
    }
    let [kernel, initramfs] = <[String; 2]>::try_from(files).map_err(|_| USAGE.to_string())?;
    let most = map::RAM_MAX >> 20;
    if mib == 0 || mib > most {
        return Err(format!("--ram: 1 to {most} MiB"));
    }
    Ok(Options { kernel, initramfs, ram: (mib << 20) as usize, command_line, stepper, disks, network })
}

/// A signal asked for the end.
static SIGNALLED: AtomicBool = AtomicBool::new(false);
/// The terminal as it was, while it is raw.
static SAVED: OnceLock<libc::termios> = OnceLock::new();

extern "C" fn signalled(_signal: libc::c_int) {
    SIGNALLED.store(true, Ordering::Relaxed);
}

fn restore() {
    if let Some(saved) = SAVED.get() {
        // SAFETY: a termios that tcgetattr filled, for the descriptor it came from.
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, saved) };
    }
}

/// Keys go to the guest as they are typed while this lives.
struct Raw;

impl Raw {
    /// Nothing to do if standard input is not a terminal.
    fn new() -> io::Result<Option<Raw>> {
        // SAFETY: asks about a descriptor.
        if unsafe { libc::isatty(libc::STDIN_FILENO) } == 0 {
            return Ok(None);
        }
        // SAFETY: a termios is plain numbers, so zeros are one, and tcgetattr fills it.
        let mut saved: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: the pointer is to a termios of our own.
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut saved) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let _ = SAVED.set(saved);
        // A release build aborts on a panic, so no destructor would put the terminal back.
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            report(info);
        }));
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
            // SAFETY: the handler only stores to an atomic.
            unsafe { libc::signal(signal, signalled as extern "C" fn(libc::c_int) as libc::sighandler_t) };
        }
        let mut raw = saved;
        // SAFETY: changes the flags of a termios of our own, then sets it on the terminal.
        unsafe { libc::cfmakeraw(&mut raw) };
        // SAFETY: as above.
        if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &raw) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(Raw))
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        restore();
    }
}

/// What is typed, waiting until the serial port has room.
struct Keyboard {
    waiting: Vec<u8>,
    open: bool,
    terminal: bool,
}

impl Keyboard {
    /// Take what there is, waiting up to `wait` for it, or for ever with none. False for the end key.
    fn read(&mut self, wait: Option<Duration>) -> io::Result<bool> {
        if !self.open {
            std::thread::sleep(wait.unwrap_or_default());
            return Ok(true);
        }
        // Leave the rest of a pipe where it is while the guest is behind; a terminal is always read, for
        // the end key.
        let full = !self.terminal && self.waiting.len() >= 4096;
        let mut fd = libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 };
        let timeout = wait.map_or(-1, |w| w.as_millis().try_into().unwrap_or(libc::c_int::MAX));
        // SAFETY: one pollfd of our own.
        let ready = unsafe { libc::poll(&mut fd, libc::nfds_t::from(!full), timeout) };
        if ready <= 0 {
            let error = io::Error::last_os_error();
            return match ready {
                0 => Ok(true),
                // A signal; the loop looks at which.
                _ if error.kind() == io::ErrorKind::Interrupted => Ok(true),
                _ => Err(error),
            };
        }
        let mut bytes = [0u8; 256];
        // Not through `io::stdin`, which keeps what poll can no longer see.
        // SAFETY: reads at most the length of the buffer into it.
        let got = unsafe { libc::read(libc::STDIN_FILENO, bytes.as_mut_ptr().cast(), bytes.len()) };
        match usize::try_from(got) {
            Ok(0) => self.open = false,
            Ok(n) => {
                let typed = &bytes[..n];
                if self.terminal && typed.contains(&END) {
                    return Ok(false);
                }
                self.waiting.extend_from_slice(typed);
            }
            Err(_) => return Err(io::Error::last_os_error()),
        }
        Ok(true)
    }

    /// Type what waits; answers whether the serial port took anything.
    fn give(&mut self, machine: &mut Machine) -> bool {
        let taken = machine.type_in(&self.waiting);
        self.waiting.drain(..taken);
        taken != 0
    }
}

/// Run until something ends it, and say what did.
fn run(machine: &mut Machine, terminal: bool, network: bool) -> io::Result<String> {
    let mut keyboard = Keyboard { waiting: Vec::new(), open: true, terminal };
    let mut out = io::stdout().lock();
    let (mut slept, mut due) = (0, Instant::now());
    let mut idle = false;
    loop {
        if SIGNALLED.load(Ordering::Relaxed) {
            return Ok("ended by a signal".into());
        }
        // Wait out what the guest slept, or for a key when only that can wake it.
        let left = due.saturating_duration_since(Instant::now());
        if network {
            let time = if idle || left > WHILE { WHILE } else { left.max(MOMENT) };
            if machine.listen(time) {
                (idle, due) = (false, Instant::now());
            }
        }
        let left = due.saturating_duration_since(Instant::now());
        let wait = match idle {
            // The network may wake it as well as a key, so it is only looked whether there is one.
            _ if network && (idle || left >= Duration::from_millis(1)) => Some(Duration::ZERO),
            true if keyboard.open && keyboard.waiting.is_empty() => None,
            // The port had no room for all of it: no key has to come for the rest to go. Not zero, so
            // that a port that still refuses does not keep this loop busy.
            true if keyboard.open => Some(Duration::from_millis(10)),
            true if keyboard.waiting.is_empty() => return Ok(ASLEEP.into()),
            true => Some(Duration::ZERO),
            false if left >= Duration::from_millis(1) => Some(left),
            false => Some(Duration::ZERO),
        };
        if !keyboard.read(wait)? {
            return Ok("ended with Ctrl-]".into());
        }
        let given = keyboard.give(machine);
        if network && !given && (idle || left >= Duration::from_millis(1)) {
            continue;
        }
        if idle && !given {
            if !keyboard.open {
                return Ok(ASLEEP.into());
            }
            continue;
        }
        let stopped = machine.run(machine.time().saturating_add(SLICE));
        let printed = machine.printed();
        if !printed.is_empty() {
            out.write_all(&printed)?;
            out.flush()?;
        }
        due = due.max(Instant::now()) + Duration::from_nanos(machine.slept() - slept);
        slept = machine.slept();
        idle = false;
        let why = match stopped {
            Stopped::Time => continue,
            Stopped::Idle if machine.cpu.flags & IF != 0 => {
                idle = true;
                continue;
            }
            Stopped::Idle => "the processor halted with interrupts off".into(),
            Stopped::Off => "the guest powered off".into(),
            Stopped::Reset => "the guest asked for a restart".into(),
            Stopped::Shutdown => format!("triple fault at RIP {:#x}", machine.cpu.rip),
            Stopped::Unsupported(op) => {
                format!("the interpreter lacks {op:?}, at RIP {:#x}", machine.cpu.rip)
            }
        };
        return Ok(why);
    }
}

fn start(options: &Options) -> Result<Machine, String> {
    let file = |path: &str| std::fs::read(path).map_err(|e| format!("{path}: {e}"));
    let (kernel, initramfs) = (file(&options.kernel)?, file(&options.initramfs)?);
    let engine: Box<dyn Engine<PcMemory> + Send> =
        if options.stepper { Box::new(Stepper) } else { Box::new(Blocks::new()) };
    let started = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut machine = Machine::new(options.ram, engine, started);
    for (n, path) in options.disks.iter().enumerate() {
        let disk = std::fs::File::options().read(true).write(true).open(path).map_err(|e| format!("{path}: {e}"))?;
        machine.attach_disk(disk, &format!("PC{n}")).map_err(|e| format!("{path}: {e}"))?;
    }
    if options.network {
        machine.attach_network(MAC);
    }
    linux::load(&mut machine, &kernel, &initramfs, &options.command_line)?;
    Ok(machine)
}

fn main() -> ExitCode {
    let started = options(std::env::args().skip(1)).and_then(|o| Ok((start(&o)?, o.network)));
    let (mut machine, network) = match started {
        Ok(started) => started,
        Err(why) => {
            eprintln!("pc: {why}");
            return ExitCode::FAILURE;
        }
    };
    let ended = Raw::new().and_then(|raw| run(&mut machine, raw.is_some(), network));
    // The terminal is as it was again, the guest's last line maybe not.
    let time = |nanoseconds: u64| nanoseconds as f64 / 1e9;
    match ended {
        Ok(why) => {
            eprintln!(
                "\npc: {why} ({:.3} s of guest time, {:.3} s asleep)",
                time(machine.time()),
                time(machine.slept())
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("\npc: {error}");
            ExitCode::FAILURE
        }
    }
}
