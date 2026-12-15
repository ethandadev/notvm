//! Which of the Mac's cores a machine runs on: its performance cores, its efficiency cores, or wherever macOS likes.
//! A thread's quality-of-service class is what macOS goes by, and only the thread itself can set it, so each thread
//! that does the machine's work holds a [`Follow`] and checks it as it goes. With the battery saver on, the machine
//! keeps to the efficiency cores while the Mac runs on its battery.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cores {
    /// As macOS likes: the processors at a high class, or at a low one with `--background`.
    Any = 0,
    Performance = 1,
    Efficiency = 2,
}

impl Cores {
    pub fn parse(name: &str) -> Option<Cores> {
        match name {
            "any" => Some(Cores::Any),
            "performance" => Some(Cores::Performance),
            "efficiency" => Some(Cores::Efficiency),
            _ => None,
        }
    }

    fn from_u8(v: u8) -> Cores {
        match v {
            1 => Cores::Performance,
            2 => Cores::Efficiency,
            _ => Cores::Any,
        }
    }
}

/// What a thread does for the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Runs one of the guest's processors.
    Processor,
    /// Does a device's work away from the processors.
    Worker,
}

static CHOSEN: AtomicU8 = AtomicU8::new(Cores::Any as u8);
static BACKGROUND: AtomicBool = AtomicBool::new(false);
static SAVER: AtomicBool = AtomicBool::new(false);
static ON_BATTERY: AtomicBool = AtomicBool::new(false);
/// The app says the Mac is hot or in Low Power Mode, and the machine is to keep to the efficiency cores meanwhile.
static PRESSURE: AtomicBool = AtomicBool::new(false);
/// Changed whenever the class the threads should have changes.
static GENERATION: AtomicU32 = AtomicU32::new(0);

/// Set once, before the machine runs.
pub fn configure(cores: Cores, background: bool, battery_saver: bool) {
    CHOSEN.store(cores as u8, Ordering::Relaxed);
    BACKGROUND.store(background, Ordering::Relaxed);
    SAVER.store(battery_saver, Ordering::Relaxed);
    GENERATION.fetch_add(1, Ordering::Release);
}

/// The cores a machine with the choice `chosen` should be on: the efficiency cores while the Mac is under pressure (hot,
/// or in Low Power Mode, as the app tells it), and while the battery saver is on and the Mac runs on its battery;
/// otherwise as chosen.
pub fn decide(chosen: Cores, saver: bool, on_battery: bool, pressure: bool) -> Cores {
    if pressure || (saver && on_battery) {
        Cores::Efficiency
    } else {
        chosen
    }
}

/// The cores the machine should be on now.
pub fn effective() -> Cores {
    decide(
        Cores::from_u8(CHOSEN.load(Ordering::Relaxed)),
        SAVER.load(Ordering::Relaxed),
        ON_BATTERY.load(Ordering::Relaxed),
        PRESSURE.load(Ordering::Relaxed),
    )
}

/// Note that the Mac is under pressure, or no longer. Moves the machine's threads at once, whether or not the battery
/// saver is on: the app asks only where the person has agreed to it.
pub fn set_pressure(on: bool) {
    if PRESSURE.swap(on, Ordering::Relaxed) != on {
        GENERATION.fetch_add(1, Ordering::Release);
        let now = if on {
            "the Mac is hot or in Low Power Mode: efficiency cores"
        } else {
            "the Mac is cool again: cores as chosen"
        };
        eprintln!("[notvm] {now}");
    }
}

/// The class a thread in `role` gets.
pub fn class(role: Role, cores: Cores, background: bool) -> libc::qos_class_t {
    use libc::qos_class_t::*;
    match (role, cores) {
        (_, Cores::Performance) => QOS_CLASS_USER_INTERACTIVE,
        // Only the background class keeps a thread off the performance cores altogether. Devices get the class above
        // it, which prefers the efficiency cores without holding back the disk.
        (Role::Processor, Cores::Efficiency) => QOS_CLASS_BACKGROUND,
        (Role::Worker, Cores::Efficiency) => QOS_CLASS_UTILITY,
        (Role::Processor, Cores::Any) if background => QOS_CLASS_UTILITY,
        (Role::Processor, Cores::Any) => QOS_CLASS_USER_INTERACTIVE,
        (Role::Worker, Cores::Any) => QOS_CLASS_DEFAULT,
    }
}

/// Keeps the calling thread at the class its role should have.
pub struct Follow {
    role: Role,
    generation: u32,
}

impl Follow {
    /// Set the calling thread's class for `role`.
    pub fn new(role: Role) -> Follow {
        let mut follow = Follow { role, generation: GENERATION.load(Ordering::Acquire).wrapping_sub(1) };
        follow.keep_up();
        follow
    }

    /// Set the class again if what it should be has changed. Cheap enough to call on every turn of a loop.
    pub fn keep_up(&mut self) {
        let now = GENERATION.load(Ordering::Acquire);
        if now != self.generation {
            self.generation = now;
            let class = class(self.role, effective(), BACKGROUND.load(Ordering::Relaxed));
            // SAFETY: changes only the calling thread.
            unsafe { libc::pthread_set_qos_class_self_np(class, 0) };
        }
    }
}

/// Note whether the Mac runs on its battery. Matters only with the battery saver on.
pub fn set_on_battery(on: bool) {
    if ON_BATTERY.swap(on, Ordering::Relaxed) != on && SAVER.load(Ordering::Relaxed) {
        GENERATION.fetch_add(1, Ordering::Release);
        let now = if on { "on battery power: efficiency cores" } else { "on AC power: cores as chosen" };
        eprintln!("[notvm] battery saver: {now}");
    }
}

/// Look at the Mac's power source now and every 30 seconds after.
pub fn watch_battery() {
    set_on_battery(on_battery());
    std::thread::spawn(|| {
        // SAFETY: changes only this thread.
        unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
        loop {
            std::thread::sleep(Duration::from_secs(30));
            set_on_battery(on_battery());
        }
    });
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> *const std::ffi::c_void;
    fn IOPSGetProvidingPowerSourceType(blob: *const std::ffi::c_void) -> *const std::ffi::c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: *const std::ffi::c_void);
    fn CFStringGetCString(s: *const std::ffi::c_void, buf: *mut libc::c_char, size: isize, encoding: u32) -> u8;
}

const UTF8: u32 = 0x0800_0100;

/// Whether the Mac is running on its battery, as IOKit says. A Mac without one never is.
pub fn on_battery() -> bool {
    // SAFETY: the blob is released after the string, which belongs to it, has been read.
    unsafe {
        let blob = IOPSCopyPowerSourcesInfo();
        if blob.is_null() {
            return false;
        }
        let kind = IOPSGetProvidingPowerSourceType(blob);
        let mut buf = [0 as libc::c_char; 64];
        let read = !kind.is_null() && CFStringGetCString(kind, buf.as_mut_ptr(), buf.len() as isize, UTF8) != 0;
        CFRelease(blob);
        read && std::ffi::CStr::from_ptr(buf.as_ptr()).to_bytes() == b"Battery Power"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libc::qos_class_t::*;

    #[test]
    fn classes_follow_the_choice() {
        assert_eq!(class(Role::Processor, Cores::Any, false) as u32, QOS_CLASS_USER_INTERACTIVE as u32);
        assert_eq!(class(Role::Processor, Cores::Any, true) as u32, QOS_CLASS_UTILITY as u32);
        assert_eq!(class(Role::Processor, Cores::Efficiency, false) as u32, QOS_CLASS_BACKGROUND as u32);
        assert_eq!(class(Role::Processor, Cores::Performance, true) as u32, QOS_CLASS_USER_INTERACTIVE as u32);
        assert_eq!(class(Role::Worker, Cores::Any, true) as u32, QOS_CLASS_DEFAULT as u32);
        assert_eq!(class(Role::Worker, Cores::Efficiency, false) as u32, QOS_CLASS_UTILITY as u32);
        assert_eq!(class(Role::Worker, Cores::Performance, false) as u32, QOS_CLASS_USER_INTERACTIVE as u32);
    }

    #[test]
    fn names() {
        assert_eq!(Cores::parse("efficiency"), Some(Cores::Efficiency));
        assert_eq!(Cores::parse("performance"), Some(Cores::Performance));
        assert_eq!(Cores::parse("any"), Some(Cores::Any));
        assert_eq!(Cores::parse("fast"), None);
    }

    #[test]
    fn the_power_source_can_be_read() {
        // Either answer is right; this checks only that asking does not crash.
        let _ = on_battery();
    }

    #[test]
    fn pressure_and_the_battery_each_move_the_machine_to_the_efficiency_cores() {
        use Cores::*;
        // As chosen when nothing asks otherwise, whatever was chosen.
        for chosen in [Any, Performance, Efficiency] {
            assert_eq!(decide(chosen, false, false, false), chosen);
            assert_eq!(decide(chosen, true, false, false), chosen);
            // On battery counts only with the saver on.
            assert_eq!(decide(chosen, false, true, false), chosen);
            assert_eq!(decide(chosen, true, true, false), Efficiency);
            // Pressure counts with or without it.
            assert_eq!(decide(chosen, false, false, true), Efficiency);
            assert_eq!(decide(chosen, true, true, true), Efficiency);
        }
    }

    #[test]
    fn the_battery_saver_moves_to_efficiency_on_battery_and_back() {
        configure(Cores::Performance, false, true);
        set_on_battery(false);
        assert_eq!(effective(), Cores::Performance);
        let mut follow = Follow::new(Role::Processor);
        extern "C" {
            fn qos_class_self() -> u32;
        }
        // SAFETY: reads the calling thread's class.
        let now = || unsafe { qos_class_self() };
        assert_eq!(now(), QOS_CLASS_USER_INTERACTIVE as u32);
        set_on_battery(true);
        assert_eq!(effective(), Cores::Efficiency);
        follow.keep_up();
        assert_eq!(now(), QOS_CLASS_BACKGROUND as u32);
        set_on_battery(false);
        follow.keep_up();
        assert_eq!(now(), QOS_CLASS_USER_INTERACTIVE as u32);
        // Pressure does the same without the saver, and is let go of in turn.
        configure(Cores::Performance, false, false);
        set_pressure(true);
        assert_eq!(effective(), Cores::Efficiency);
        follow.keep_up();
        assert_eq!(now(), QOS_CLASS_BACKGROUND as u32);
        set_pressure(false);
        follow.keep_up();
        assert_eq!(now(), QOS_CLASS_USER_INTERACTIVE as u32);
        configure(Cores::Any, false, false);
    }
}
