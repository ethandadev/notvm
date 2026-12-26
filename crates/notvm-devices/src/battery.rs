//! The host's battery and power adapter, as registers that the guest's ACPI methods read (see `dsdt.asl`), the way a
//! laptop's embedded controller reports them.
use notvm_core::bus::Device;
use notvm_core::state::{Reader, Writer};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Capacity the guest is told a full battery holds. Matches `_BIF` in the DSDT, which a laptop profile has its own of
/// (`Battery::with_full`).
const FULL: u32 = 47820;

/// ACPI `_BST` state bits.
const DISCHARGING: u32 = 1;
const CHARGING: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Power {
    pub on_ac: bool,
    pub present: bool,
    pub percent: u32,
    pub charging: bool,
}

impl Default for Power {
    fn default() -> Power {
        Power { on_ac: true, present: true, percent: 100, charging: false }
    }
}

/// Read what `pmset -g batt` prints. A Mac without a battery lists only its power source.
pub fn parse(report: &str) -> Option<Power> {
    let source = report.lines().next()?;
    let on_ac = source.contains("'AC Power'");
    if !on_ac && !source.contains("'Battery Power'") {
        return None;
    }
    let Some(line) = report.lines().find(|l| l.contains("InternalBattery")) else {
        return Some(Power { on_ac, present: false, ..Power::default() });
    };
    let mut fields = line.split(';').map(str::trim);
    let percent = fields.next()?.rsplit(char::is_whitespace).next()?.strip_suffix('%')?.parse().ok()?;
    let charging = matches!(fields.next(), Some("charging" | "finishing charge"));
    Some(Power { on_ac, present: true, percent, charging })
}

fn host_power() -> Option<Power> {
    let out = Command::new("/usr/bin/pmset").args(["-g", "batt"]).output().ok()?;
    parse(&String::from_utf8_lossy(&out.stdout))
}

/// How warm the processor is and how fast the fan turns, made up from how hard the guest is working: a sensor that
/// never moves is not one.
#[derive(Clone, Copy, Debug)]
pub struct Cooling {
    /// Degrees Celsius.
    celsius: f64,
    fan_rpm: u32,
}

impl Default for Cooling {
    fn default() -> Cooling {
        Cooling { celsius: 39.0, fan_rpm: 2300 }
    }
}

impl Cooling {
    /// Two seconds on. `load` is the share of its processors' time the guest used, `chance` any number.
    pub fn step(&mut self, load: f64, chance: u32) {
        let load = load.clamp(0.0, 1.0);
        // Heat follows the work slowly, as a heat sink does, and no two readings are quite alike.
        self.celsius += (38.0 + 47.0 * load - self.celsius) * 0.12;
        self.celsius += f64::from(chance % 11) / 10.0 - 0.5;
        self.celsius = self.celsius.clamp(34.0, 92.0);
        let fan = 2300.0 + (self.celsius - 45.0).max(0.0) * 70.0;
        self.fan_rpm = fan as u32 + (chance >> 8) % 60;
    }
}

/// Processor time this process has used so far, which is the guest's and what it takes to run it.
fn used() -> Duration {
    // SAFETY: the call fills the structure it is given.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    };
    let of = |t: libc::timeval| Duration::new(t.tv_sec as u64, t.tv_usec as u32 * 1000);
    of(usage.ru_utime) + of(usage.ru_stime)
}

pub struct Battery(Arc<Mutex<(Power, Cooling)>>, u32);

impl Battery {
    /// The same battery with the last full capacity of a laptop profile's DSDT, so that a full Mac battery reads full.
    pub fn with_full(mut self, full: u32) -> Battery {
        self.1 = full;
        self
    }

    /// How fast the fan the guest is told of turns, asked whenever wanted.
    pub fn fan(&self) -> impl Fn() -> u32 + Send + 'static {
        let state = self.0.clone();
        move || state.lock().unwrap().1.fan_rpm
    }

    /// A battery that follows the host's, looked at every ten seconds, and sensors that follow the load on a
    /// machine of `cpus` processors.
    pub fn of_host(cpus: u32) -> Battery {
        let state = Arc::new(Mutex::new((host_power().unwrap_or_default(), Cooling::default())));
        let shared = state.clone();
        std::thread::spawn(move || {
            let (mut before, mut at) = (used(), Instant::now());
            for turn in 1u32..=u32::MAX {
                std::thread::sleep(Duration::from_secs(2));
                let (now, then) = (used(), Instant::now());
                let load = (now - before).as_secs_f64() / (then - at).as_secs_f64() / f64::from(cpus.max(1));
                (before, at) = (now, then);
                let chance = then.elapsed().subsec_nanos() ^ now.subsec_micros().wrapping_mul(0x9e37_79b9);
                shared.lock().unwrap().1.step(load, chance);
                if turn % 5 == 0 {
                    if let Some(p) = host_power() {
                        shared.lock().unwrap().0 = p;
                    }
                }
            }
        });
        Battery(state, FULL)
    }
}

/// The registers, one 32-bit word each: adapter, state, remaining mWh, rate mW, millivolts, battery present,
/// temperature in tenths of a kelvin, fan speed.
fn register(p: Power, index: u64, full: u32) -> u32 {
    match index {
        0 => p.on_ac as u32,
        1 if p.charging => CHARGING,
        1 if !p.on_ac => DISCHARGING,
        2 => full * p.percent.min(100) / 100,
        3 => 0xffff_ffff, // unknown
        4 => 12300,
        5 => p.present as u32,
        _ => 0,
    }
}

impl Device for Battery {
    fn read(&mut self, off: u64, _size: usize) -> u64 {
        let (power, cooling) = *self.0.lock().unwrap();
        match off / 4 {
            6 => (2732.0 + cooling.celsius * 10.0) as u64,
            7 => cooling.fan_rpm.into(),
            index => register(power, index, self.1).into(),
        }
    }

    fn write(&mut self, _off: u64, _size: usize, _val: u64) {}

    // It is the Mac's battery, read again after a resume.
    fn save(&mut self, _w: &mut Writer) -> Result<(), String> {
        Ok(())
    }

    fn restore(&mut self, _r: &mut Reader) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_sensors_follow_the_load() {
        let mut cooling = Cooling::default();
        (0..60).for_each(|turn| cooling.step(1.0, turn * 7919));
        let (hot, fast) = (cooling.celsius, cooling.fan_rpm);
        (0..60).for_each(|turn| cooling.step(0.0, turn * 7919));
        assert!(hot > 75.0 && cooling.celsius < 45.0, "{hot} then {}", cooling.celsius);
        assert!(fast > 4000 && cooling.fan_rpm < 2700, "{fast} then {}", cooling.fan_rpm);
    }

    use super::*;

    #[test]
    fn reads_pmset() {
        let on_battery = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1)\t50%; discharging; 0:47 remaining present: true\n";
        assert_eq!(parse(on_battery), Some(Power { on_ac: false, present: true, percent: 50, charging: false }));
        let plugged =
            "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t98%; charging; 1:02 remaining present: true\n";
        assert_eq!(parse(plugged), Some(Power { on_ac: true, present: true, percent: 98, charging: true }));
        assert_eq!(parse("Now drawing from 'AC Power'\n").map(|p| p.present), Some(false));
        assert_eq!(parse("something else"), None);
    }

    #[test]
    fn registers_follow_the_state() {
        let p = Power { on_ac: false, present: true, percent: 50, charging: false };
        assert_eq!([0, 1, 2, 5].map(|i| register(p, i, FULL)), [0, DISCHARGING, FULL / 2, 1]);
        assert_eq!(register(p, 2, 53350), 26675);
        assert_eq!(register(Power::default(), 1, FULL), 0);
    }
}
