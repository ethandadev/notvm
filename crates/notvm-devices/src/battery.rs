//! The host's battery and power adapter, as registers that the guest's ACPI methods read (see `dsdt.asl`), the way a
//! laptop's embedded controller reports them.
use notvm_core::bus::Device;
use notvm_core::state::{Reader, Writer};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Capacity the guest is told a full battery holds, in mWh. Matches `_BIF` in the DSDT.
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

pub struct Battery(Arc<Mutex<Power>>);

impl Battery {
    /// A battery that follows the host's, looked at every ten seconds.
    pub fn of_host() -> Battery {
        let power = Arc::new(Mutex::new(host_power().unwrap_or_default()));
        let shared = power.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(10));
            if let Some(p) = host_power() {
                *shared.lock().unwrap() = p;
            }
        });
        Battery(power)
    }
}

/// The registers, one 32-bit word each: adapter, state, remaining mWh, rate mW, millivolts, battery present.
fn register(p: Power, index: u64) -> u32 {
    match index {
        0 => p.on_ac as u32,
        1 if p.charging => CHARGING,
        1 if !p.on_ac => DISCHARGING,
        2 => FULL * p.percent.min(100) / 100,
        3 => 0xffff_ffff, // unknown
        4 => 12300,
        5 => p.present as u32,
        _ => 0,
    }
}

impl Device for Battery {
    fn read(&mut self, off: u64, _size: usize) -> u64 {
        register(*self.0.lock().unwrap(), off / 4).into()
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
        assert_eq!([0, 1, 2, 5].map(|i| register(p, i)), [0, DISCHARGING, FULL / 2, 1]);
        assert_eq!(register(Power::default(), 1), 0);
    }
}
