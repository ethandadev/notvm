//! The host's battery and power adapter, as registers that the guest's ACPI methods read (see `dsdt.asl`), the way a
//! laptop's embedded controller reports them.
use notvm_core::bus::Device;
use notvm_core::state::{Reader, Writer};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Capacity the guest is told a full battery holds. Matches `_BIF` in the DSDT, which a laptop profile has its own of
/// (`Battery::with_full`).
const FULL: u32 = 47820;

/// What the registers say of a cycle count that is not known, as ACPI does.
const UNKNOWN: u32 = 0xffff_ffff;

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

/// Whether the guest is told the adapter is out, whatever the Mac says.
static UNPLUGGED: AtomicBool = AtomicBool::new(false);

/// Tell the guest the machine runs on its battery, or go back to saying what the Mac does.
pub fn pretend_unplugged(on: bool) {
    UNPLUGGED.store(on, Ordering::Relaxed);
}

pub fn pretending_unplugged() -> bool {
    UNPLUGGED.load(Ordering::Relaxed)
}

impl Power {
    /// The same with the adapter out: the battery, if there is one, discharges. A machine with no battery cannot run
    /// without its adapter, so it stays in.
    fn unplugged(self) -> Power {
        match self.present {
            true => Power { on_ac: false, charging: false, ..self },
            false => self,
        }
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

/// The Mac's own battery as it ages: how often it has been charged through, and how much of what it was made for it
/// still holds, in thousandths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wear {
    pub cycles: u32,
    pub health: u32,
}

/// Read what `ioreg -rn AppleSmartBattery` prints.
pub fn parse_wear(report: &str) -> Option<Wear> {
    let number = |key: &str| {
        let key = format!("\"{key}\" = ");
        report.lines().find_map(|l| l.split_once(&key)?.1.trim().parse::<u64>().ok())
    };
    let design = number("DesignCapacity").filter(|&d| d > 0)?;
    // What System Settings calls maximum capacity comes from the first; older Macs have only the second.
    let holds = number("NominalChargeCapacity").or_else(|| number("AppleRawMaxCapacity"))?;
    // A new battery holds a little more than it is sold as, which no guest expects.
    let health = (holds.saturating_mul(1000) / design).clamp(500, 1000) as u32;
    Some(Wear { cycles: number("CycleCount")?.min(u64::from(UNKNOWN)) as u32, health })
}

fn host_wear() -> Option<Wear> {
    let out = Command::new("/usr/sbin/ioreg").args(["-rn", "AppleSmartBattery"]).output().ok()?;
    parse_wear(&String::from_utf8_lossy(&out.stdout))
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

/// What the thread that watches the Mac keeps for the registers.
struct Host {
    power: Power,
    cooling: Cooling,
    wear: Option<Wear>,
}

pub struct Battery {
    host: Arc<Mutex<Host>>,
    full: u32,
    /// The design capacity of a machine that is shown its battery's wear; without it the battery never ages.
    design: Option<u32>,
}

impl Battery {
    /// The same battery with the last full capacity of a laptop profile's DSDT, so that a full Mac battery reads full.
    pub fn with_full(mut self, full: u32) -> Battery {
        self.full = full;
        self
    }

    /// The same battery, aged as the Mac's is: of a design capacity of `design` it holds the share the Mac's holds.
    pub fn with_wear(mut self, design: u32) -> Battery {
        self.design = Some(design);
        self
    }

    /// How fast the fan the guest is told of turns, asked whenever wanted.
    pub fn fan(&self) -> impl Fn() -> u32 + Send + 'static {
        let state = self.host.clone();
        move || state.lock().unwrap().cooling.fan_rpm
    }

    /// A battery that follows the host's, looked at every ten seconds, and sensors that follow the load on a
    /// machine of `cpus` processors.
    pub fn of_host(cpus: u32) -> Battery {
        let power = host_power().unwrap_or_default();
        let state = Arc::new(Mutex::new(Host { power, cooling: Cooling::default(), wear: host_wear() }));
        let shared = state.clone();
        std::thread::spawn(move || {
            let (mut before, mut at) = (used(), Instant::now());
            for turn in 1u32..=u32::MAX {
                std::thread::sleep(Duration::from_secs(2));
                let (now, then) = (used(), Instant::now());
                let load = (now - before).as_secs_f64() / (then - at).as_secs_f64() / f64::from(cpus.max(1));
                (before, at) = (now, then);
                let chance = then.elapsed().subsec_nanos() ^ now.subsec_micros().wrapping_mul(0x9e37_79b9);
                shared.lock().unwrap().cooling.step(load, chance);
                if turn % 5 == 0 {
                    if let Some(p) = host_power() {
                        shared.lock().unwrap().power = p;
                    }
                }
                // A battery ages over weeks: once in ten minutes is often.
                if turn % 300 == 0 {
                    if let Some(w) = host_wear() {
                        shared.lock().unwrap().wear = Some(w);
                    }
                }
            }
        });
        Battery { host: state, full: FULL, design: None }
    }

    /// What a full battery holds now.
    fn last_full(&self, wear: Option<Wear>) -> u32 {
        match (self.design, wear) {
            (Some(design), Some(w)) => (u64::from(design) * u64::from(w.health) / 1000) as u32,
            _ => self.full,
        }
    }
}

/// The registers, one 32-bit word each: adapter, state, remaining mWh, rate mW, millivolts, battery present,
/// temperature in tenths of a kelvin, fan speed; and, for `_BIX` (`power.asl`), cycle count and last full capacity.
fn register(p: Power, index: u64, full: u32) -> u32 {
    match index {
        0 => p.on_ac as u32,
        1 if p.charging => CHARGING,
        1 if !p.on_ac => DISCHARGING,
        2 => full * p.percent.min(100) / 100,
        3 => UNKNOWN,
        4 => 12300,
        5 => p.present as u32,
        _ => 0,
    }
}

impl Device for Battery {
    fn read(&mut self, off: u64, _size: usize) -> u64 {
        let (power, cooling, wear) = {
            let host = self.host.lock().unwrap();
            (host.power, host.cooling, host.wear)
        };
        let power = if pretending_unplugged() { power.unplugged() } else { power };
        let full = self.last_full(wear);
        match off / 4 {
            6 => (2732.0 + cooling.celsius * 10.0) as u64,
            7 => cooling.fan_rpm.into(),
            8 => wear.map_or(UNKNOWN, |w| w.cycles).into(),
            9 => full.into(),
            index => register(power, index, full).into(),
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
    fn unplugged_it_discharges_and_one_without_a_battery_stays_plugged_in() {
        let charging = Power { on_ac: true, present: true, percent: 80, charging: true };
        assert_eq!([0, 1, 2].map(|i| register(charging.unplugged(), i, 100)), [0, DISCHARGING, 80]);
        let desktop = Power { present: false, ..Power::default() };
        assert_eq!(desktop.unplugged(), desktop);
    }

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
    fn reads_the_wear() {
        let report = "  |   \"CycleCount\" = 497\n      \"NominalChargeCapacity\" = 7357\n      \"DesignCapacity\" = 8579\n      \"BatteryData\" = {\"DesignCapacity\"=1}\n";
        assert_eq!(parse_wear(report), Some(Wear { cycles: 497, health: 857 }));
        let new = report.replace("7357", "9000");
        assert_eq!(parse_wear(&new).map(|w| w.health), Some(1000));
        assert_eq!(parse_wear("no battery"), None);
    }

    #[test]
    fn a_worn_battery_holds_its_share_of_the_design() {
        let host = Host { power: Power::default(), cooling: Cooling::default(), wear: None };
        let plain = Battery { host: Arc::new(Mutex::new(host)), full: 55290, design: None };
        let wear = Some(Wear { cycles: 3, health: 800 });
        assert_eq!(plain.last_full(wear), 55290);
        let mut worn = plain.with_wear(57000);
        assert_eq!((worn.last_full(wear), worn.last_full(None)), (45600, 55290));
        worn.host.lock().unwrap().wear = wear;
        assert_eq!([8, 9, 2].map(|i| worn.read(i * 4, 4)), [3, 45600, 45600]);
    }

    #[test]
    fn registers_follow_the_state() {
        let p = Power { on_ac: false, present: true, percent: 50, charging: false };
        assert_eq!([0, 1, 2, 5].map(|i| register(p, i, FULL)), [0, DISCHARGING, FULL / 2, 1]);
        assert_eq!(register(p, 2, 53350), 26675);
        assert_eq!(register(Power::default(), 1, FULL), 0);
    }
}
