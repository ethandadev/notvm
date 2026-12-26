//! The host's battery and power adapter, as registers that the guest's ACPI methods read (see `dsdt.asl`), the way a
//! laptop's embedded controller reports them.
use notvm_core::bus::Device;
use notvm_core::smbios::HardwareProfile;
use notvm_core::state::{Reader, Writer};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Capacity the guest is told a full battery holds. Matches `_BIF` in the DSDT, which a laptop profile has its own of
/// (`Battery::with_full`).
const FULL: u32 = 47820;

/// What the registers say of a cycle count that is not known, as ACPI does.
const UNKNOWN: u32 = 0xffff_ffff;

/// Where the processors' performance registers are in the window (`acpi::cpc` names the same): from `DESIRED` on each
/// processor's word of the level its guest asks for, and from `COUNTERS` on its reference and delivered counters,
/// eight bytes each.
const DESIRED: u64 = 0x100;
const COUNTERS: u64 = 0x400;
const WINDOW: u64 = 0x1000;

/// The counters a guest divides to learn how fast its processors went (ACPI's CPPC): one counts at the nominal
/// speed, the other at the speed delivered. The Mac decides how fast its cores go, and nothing the guest asks for
/// changes it, so the speed delivered follows the load, as the fan does, and is never under the nominal one: a guest
/// that corrects its scheduler's figures for a slow processor has nothing to correct.
struct Counters {
    /// Highest and nominal performance, in the guest's units.
    highest: u32,
    nominal: u32,
    reference: u64,
    delivered: u64,
}

impl Counters {
    /// Start at the time of day in nanoseconds, so that a machine resumed does not see its counters go back. The
    /// delivered one starts as far on as it could have come.
    fn new(highest: u32, nominal: u32, now: u64) -> Counters {
        let nominal = nominal.max(1);
        let highest = highest.max(nominal);
        Counters { highest, nominal, reference: now, delivered: scaled(now, highest, nominal) }
    }

    /// Count on to `now` at a load between none and all.
    fn count(&mut self, now: u64, load: f64) {
        let spare = f64::from(self.highest - self.nominal);
        let speed = self.nominal + (spare * load.clamp(0.0, 1.0)) as u32;
        let passed = now.saturating_sub(self.reference);
        self.reference += passed;
        self.delivered += scaled(passed, speed, self.nominal);
    }
}

fn scaled(n: u64, by: u32, over: u32) -> u64 {
    (u128::from(n) * u128::from(by) / u128::from(over)) as u64
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64)
}

/// Design and last full capacity in mWh of the DSDT a machine with an identity of its own and no laptop has
/// (`BATTERY_THINKPAD_X1_CARBON_11` in `dsdt.asl`).
const OWN_DESIGN: u32 = 57000;
const OWN_FULL: u32 = 55290;

/// The pair of counters as one processor sees them. A guest reads one, then the other, and divides what each moved
/// since last time: the two have to be of the same moment, so both are taken when either is read a second time.
#[derive(Clone, Copy, Default)]
struct Sample {
    values: [u64; 2],
    /// Which of the two has been read since they were taken.
    read: [bool; 2],
}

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

/// Whether pretending does anything: the guest is shown a battery, and the Mac has one to follow.
static UNPLUGGABLE: AtomicBool = AtomicBool::new(false);

pub fn can_pretend_unplugged() -> bool {
    UNPLUGGABLE.load(Ordering::Relaxed)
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
    load: f64,
    /// How to tell the guest that the adapter went in or out, and what it was last told of it.
    tell: Option<Box<dyn Fn() + Send>>,
    told_on_ac: bool,
}

impl Host {
    /// What the guest is to see now.
    fn shown(&self) -> Power {
        if pretending_unplugged() {
            self.power.unplugged()
        } else {
            self.power
        }
    }

    fn announce(&mut self) {
        let on_ac = self.shown().on_ac;
        if on_ac != self.told_on_ac {
            self.told_on_ac = on_ac;
            if let Some(tell) = &self.tell {
                tell();
            }
        }
    }
}

pub struct Battery {
    host: Arc<Mutex<Host>>,
    full: u32,
    /// The design capacity of a machine that is shown its battery's wear; without it the battery never ages.
    design: Option<u32>,
    counters: Counters,
    samples: Vec<Sample>,
    desired: Vec<u32>,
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

    /// The same with processors of this highest and nominal performance, for `_CPC`.
    pub fn with_performance(mut self, highest: u32, nominal: u32) -> Battery {
        self.counters = Counters::new(highest, nominal, now());
        self
    }

    /// The same as the machine of `profile` shows it: the capacities its DSDT has, and, where it is shown the
    /// power tables, the Mac's wear and its processors' speeds.
    pub fn shown_as(mut self, profile: &HardwareProfile) -> Battery {
        // Every DSDT has a battery, so only the Mac decides whether there is one to unplug.
        UNPLUGGABLE.store(self.host.lock().unwrap().power.present, Ordering::Relaxed);
        let capacity = match profile.laptop {
            Some(laptop) => Some((laptop.battery.design_mwh, laptop.battery.full_mwh)),
            None => profile.has_own_hardware().then_some((OWN_DESIGN, OWN_FULL)),
        };
        let Some((design, full)) = capacity else { return self };
        self = self.with_full(full);
        match notvm_core::acpi::speeds(profile) {
            Some(speeds) => self.with_wear(design).with_performance(speeds.highest, speeds.nominal),
            None => self,
        }
    }

    /// The same, calling `tell` when the adapter goes in or out, so that the guest can be told (`GED1` in
    /// `power.asl`): within two seconds of [`pretend_unplugged`], and of a real cable within about ten. Only a machine
    /// that is shown the power tables has anything to tell: call it after [`Battery::shown_as`].
    pub fn telling(self, tell: impl Fn() + Send + 'static) -> Battery {
        if self.design.is_some() {
            self.host.lock().unwrap().tell = Some(Box::new(tell));
        }
        self
    }

    /// A battery that follows the host's, looked at every ten seconds, and sensors that follow the load on a
    /// machine of `cpus` processors.
    pub fn of_host(cpus: u32) -> Battery {
        let power = host_power().unwrap_or_default();
        let state = Arc::new(Mutex::new(Host {
            power,
            cooling: Cooling::default(),
            // Read only here: a battery ages over weeks, and a guest keeps the full capacity it read when it started,
            // so one that changed under it could leave more in the battery than a full one holds.
            wear: host_wear(),
            load: 0.0,
            tell: None,
            told_on_ac: power.on_ac,
        }));
        let shared = state.clone();
        std::thread::spawn(move || {
            let (mut before, mut at) = (used(), Instant::now());
            for turn in 1u32..=u32::MAX {
                std::thread::sleep(Duration::from_secs(2));
                let (now, then) = (used(), Instant::now());
                let load = (now - before).as_secs_f64() / (then - at).as_secs_f64() / f64::from(cpus.max(1));
                (before, at) = (now, then);
                let chance = then.elapsed().subsec_nanos() ^ now.subsec_micros().wrapping_mul(0x9e37_79b9);
                {
                    let mut host = shared.lock().unwrap();
                    host.load = load;
                    host.cooling.step(load, chance);
                    host.announce();
                }
                if turn % 5 == 0 {
                    if let Some(p) = host_power() {
                        let mut host = shared.lock().unwrap();
                        host.power = p;
                        host.announce();
                    }
                }
            }
        });
        Battery::new(state)
    }

    fn new(host: Arc<Mutex<Host>>) -> Battery {
        let samples = vec![Sample::default(); ((WINDOW - COUNTERS) / 16) as usize];
        let desired = vec![0; ((COUNTERS - DESIRED) / 4) as usize];
        Battery { host, full: FULL, design: None, counters: Counters::new(1, 1, now()), samples, desired }
    }

    /// Counter `which` (0 reference, 1 delivered) of processor `cpu`.
    fn counter(&mut self, cpu: usize, which: usize, load: f64) -> u64 {
        let Some(sample) = self.samples.get_mut(cpu) else { return 0 };
        if sample.read[which] || sample.values == [0; 2] {
            self.counters.count(now(), load);
            *sample = Sample { values: [self.counters.reference, self.counters.delivered], read: [false; 2] };
        }
        sample.read[which] = true;
        sample.values[which]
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
    fn read(&mut self, off: u64, size: usize) -> u64 {
        let (power, cooling, wear, load) = {
            let host = self.host.lock().unwrap();
            (host.shown(), host.cooling, host.wear, host.load)
        };
        if let Some(at) = off.checked_sub(COUNTERS) {
            let value = self.counter((at / 16) as usize, (at / 8 % 2) as usize, load);
            // Eight bytes at once, or a half of them.
            let value = value >> (8 * (at & 4));
            return if size == 8 { value } else { value & 0xffff_ffff };
        }
        if let Some(word) = off.checked_sub(DESIRED) {
            return self.desired.get(word as usize / 4).map_or(0, |&v| v.into());
        }
        let full = self.last_full(wear);
        match off / 4 {
            6 => (2732.0 + cooling.celsius * 10.0) as u64,
            7 => cooling.fan_rpm.into(),
            8 => wear.map_or(UNKNOWN, |w| w.cycles).into(),
            9 => full.into(),
            index => register(power, index, full).into(),
        }
    }

    // Only the performance a processor asks for is written, and it is kept to be read back.
    fn write(&mut self, off: u64, _size: usize, val: u64) {
        if let Some(word) = off.checked_sub(DESIRED) {
            if let Some(kept) = self.desired.get_mut(word as usize / 4) {
                *kept = val as u32;
            }
        }
    }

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

    fn battery() -> Battery {
        let host = Host {
            power: Power::default(),
            cooling: Cooling::default(),
            wear: None,
            load: 0.0,
            tell: None,
            told_on_ac: true,
        };
        Battery::new(Arc::new(Mutex::new(host)))
    }

    #[test]
    fn a_machine_with_no_identity_of_its_own_can_be_unplugged() {
        battery().shown_as(&HardwareProfile::default());
        assert!(can_pretend_unplugged());
    }

    #[test]
    fn the_guest_is_told_once_when_the_adapter_goes_or_comes() {
        let count = Arc::new(Mutex::new(0));
        let told = count.clone();
        let b = battery().with_wear(57000).telling(move || *told.lock().unwrap() += 1);
        for (on_ac, times) in [(true, 0), (false, 1), (false, 1), (true, 2)] {
            let mut host = b.host.lock().unwrap();
            host.power.on_ac = on_ac;
            host.announce();
            assert_eq!(*count.lock().unwrap(), times);
        }
        assert!(battery().telling(|| ()).host.lock().unwrap().tell.is_none());
    }

    #[test]
    fn the_counters_divide_to_a_speed_between_nominal_and_highest() {
        let mut c = Counters::new(3400, 2200, 1_000_000);
        for (load, speed) in [(0.0, 2200), (0.5, 2800), (1.0, 3400)] {
            let before = (c.reference, c.delivered);
            c.count(c.reference + 2_200_000, load);
            assert_eq!((c.delivered - before.1) * 2200 / (c.reference - before.0), speed);
        }
        // A machine resumed later starts past where it stopped.
        assert!(Counters::new(3400, 2200, c.reference + c.reference).delivered > c.delivered);
    }

    #[test]
    fn each_processor_keeps_the_level_it_asked_for() {
        let mut b = battery();
        b.write(DESIRED + 4, 4, 1200);
        assert_eq!([0, 4].map(|o| b.read(DESIRED + o, 4)), [0, 1200]);
        let whole = b.read(COUNTERS, 8);
        assert!(whole > u64::from(u32::MAX) && b.read(COUNTERS + 4, 4) >= whole >> 32);
    }

    /// Whichever of the two a guest reads first, and however long it takes between them and whatever the others read
    /// meanwhile, the two it gets are of one moment.
    #[test]
    fn a_pair_of_counters_is_of_one_moment() {
        for (first, second) in [(0, 8), (8, 0)] {
            let mut b = battery().with_performance(3000, 2000);
            let pair = |b: &mut Battery| {
                let one = b.read(COUNTERS + first, 8);
                std::thread::sleep(Duration::from_millis(2));
                b.read(COUNTERS + 16 + first, 8);
                let other = b.read(COUNTERS + second, 8);
                if first == 0 {
                    (one, other)
                } else {
                    (other, one)
                }
            };
            let (before, after) = (pair(&mut b), pair(&mut b));
            // No load: the speed is the nominal one exactly, but for rounding.
            assert!((after.0 - before.0).abs_diff(after.1 - before.1) <= 1, "{before:?} {after:?}");
        }
    }

    #[test]
    fn a_machine_is_shown_the_capacities_of_its_dsdt() {
        let mut own = HardwareProfile::default();
        assert_eq!(battery().shown_as(&own).full, FULL);
        own.personalize(9);
        own.set_hardware(notvm_core::hardware::V1_0);
        let shown = battery().shown_as(&own);
        assert_eq!((shown.full, shown.design), (OWN_FULL, None));
        let dsdt = notvm_core::acpi::tables_for(4, false, &own).into_iter().find(|t| t.starts_with(b"DSDT")).unwrap();
        for capacity in [OWN_DESIGN, OWN_FULL] {
            assert!(dsdt.windows(2).any(|w| w == (capacity as u16).to_le_bytes()), "{capacity}");
        }
        own.set_hardware(notvm_core::hardware::V1_1);
        let shown = battery().shown_as(&own);
        assert_eq!((shown.full, shown.design, shown.counters.nominal), (OWN_FULL, Some(OWN_DESIGN), 2300));
    }

    #[test]
    fn a_worn_battery_holds_its_share_of_the_design() {
        let plain = battery().with_full(55290);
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
