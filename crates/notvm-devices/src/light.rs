//! An ambient light sensor as a USB HID sensor (usage page 0x20), which Linux (hid-sensor-hub, hid-sensor-als, then
//! iio-sensor-proxy) and Windows read without a driver of ours. It reports the Mac's own sensor.
use crate::xhci::host::{HostDevice, Outcome, Speed};
use notvm_core::state::{Reader, Writer};
use std::ffi::{c_char, c_void, CStr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[rustfmt::skip]
const REPORT_DESC: &[u8] = &[
    0x05, 0x20, 0x09, 0x01, 0xa1, 0x01, // sensor hub
    0x09, 0x41, 0xa1, 0x00, // ambient light
    0x85, 0x01, // report 1
    // Features: reporting state, power state, report interval (ms), change sensitivity (hundredths of a lux).
    0x0a, 0x16, 0x03, 0x15, 0x00, 0x25, 0x01, 0x75, 0x08, 0x95, 0x01, 0xa1, 0x02,
    0x0a, 0x40, 0x08, 0x0a, 0x41, 0x08, 0xb1, 0x00, 0xc0,
    0x0a, 0x19, 0x03, 0x15, 0x00, 0x25, 0x05, 0xa1, 0x02,
    0x0a, 0x50, 0x08, 0x0a, 0x51, 0x08, 0x0a, 0x52, 0x08, 0x0a, 0x53, 0x08, 0x0a, 0x54, 0x08, 0x0a, 0x55, 0x08,
    0xb1, 0x00, 0xc0,
    0x0a, 0x0e, 0x03, 0x15, 0x00, 0x27, 0xff, 0xff, 0xff, 0x7f, 0x75, 0x20, 0xb1, 0x02,
    0x0a, 0xd1, 0x14, 0x15, 0x00, 0x27, 0xff, 0xff, 0x00, 0x00, 0x75, 0x10, 0x55, 0x0e, 0xb1, 0x02, 0x55, 0x00,
    // Input: sensor state, event, illuminance in lux.
    0x0a, 0x01, 0x02, 0x15, 0x00, 0x25, 0x06, 0x75, 0x08, 0xa1, 0x02,
    0x0a, 0x00, 0x08, 0x0a, 0x01, 0x08, 0x0a, 0x02, 0x08, 0x0a, 0x03, 0x08, 0x0a, 0x04, 0x08, 0x0a, 0x05, 0x08,
    0x0a, 0x06, 0x08, 0x81, 0x00, 0xc0,
    0x0a, 0x02, 0x02, 0x25, 0x05, 0xa1, 0x02,
    0x0a, 0x10, 0x08, 0x0a, 0x11, 0x08, 0x0a, 0x12, 0x08, 0x0a, 0x13, 0x08, 0x0a, 0x14, 0x08, 0x0a, 0x15, 0x08,
    0x81, 0x00, 0xc0,
    0x0a, 0xd1, 0x04, 0x15, 0x00, 0x27, 0xff, 0xff, 0xff, 0x7f, 0x75, 0x20, 0x81, 0x02,
    0xc0, 0xc0,
];

const ENDPOINT: u8 = 0x81;
const ALL_EVENTS: u8 = 1;
const FULL_POWER: u8 = 1;
/// The selectors of the input report: ready; data updated.
const READY: u8 = 1;
const UPDATED: u8 = 3;
const FASTEST: u32 = 100;
/// The longest sleep of a waiting transfer, which is how late it can see that it is cancelled: less than the 300 ms a
/// controller gives transfers to finish before a suspend.
const LONGEST_NAP: Duration = Duration::from_millis(250);

/// What the guest has set.
#[derive(Clone, Copy)]
struct Set {
    reporting: u8,
    power: u8,
    interval_ms: u32,
    sensitivity: u16,
}

impl Set {
    /// Whether the guest is to be sent reports. The report descriptor counts the selectors from 0, but Linux 6.12 was
    /// seen to set each one higher: 2 and 2 for all events at full power, and 1 and 6 for none and off. No pair means
    /// both, and the descriptor stays as machines have it.
    fn wants_events(&self) -> bool {
        [(ALL_EVENTS, FULL_POWER), (ALL_EVENTS + 1, FULL_POWER + 1)].contains(&(self.reporting, self.power))
    }
}

struct State {
    set: Set,
    /// The last reading, for when the Mac gives none.
    lux: u32,
    /// When the Mac was last asked for a report, whether or not one was sent.
    read: Option<Instant>,
    /// The reading last sent.
    sent: Option<u32>,
}

type Source = Box<dyn Fn() -> Option<u32> + Send + Sync>;

pub struct LightSensor {
    state: Mutex<State>,
    source: Source,
}

impl LightSensor {
    /// A sensor that follows the Mac's, if this Mac has one that can be read.
    pub fn of_host() -> Option<LightSensor> {
        host_lux().map(|_| LightSensor::new(Box::new(host_lux)))
    }

    fn new(source: Source) -> LightSensor {
        let set = Set { reporting: 0, power: 0, interval_ms: 1000, sensitivity: 0 };
        LightSensor { state: Mutex::new(State { set, lux: 0, read: None, sent: None }), source }
    }

    fn input(&self, state: &mut State) -> [u8; 7] {
        if let Some(lux) = (self.source)() {
            state.lux = lux.min(i32::MAX as u32);
        }
        let l = state.lux.to_le_bytes();
        [1, READY, UPDATED, l[0], l[1], l[2], l[3]]
    }

    /// How long a waiting transfer can sleep before a report could be due.
    fn nap(&self, now: Instant) -> Duration {
        let state = self.state.lock().unwrap();
        let set = state.set;
        if !set.wants_events() {
            return LONGEST_NAP;
        }
        let interval = Duration::from_millis(set.interval_ms.max(FASTEST).into());
        let left = state.read.map_or(Duration::ZERO, |at| interval.saturating_sub(now.saturating_duration_since(at)));
        left.min(LONGEST_NAP)
    }

    /// The report to send on the interrupt endpoint, if one is due: the guest wants events, an interval has passed and
    /// the light has changed by as much as the guest cares about.
    fn due(&self, now: Instant) -> Option<[u8; 7]> {
        let mut state = self.state.lock().unwrap();
        let set = state.set;
        if !set.wants_events() {
            return None;
        }
        let interval = Duration::from_millis(set.interval_ms.max(FASTEST).into());
        if state.read.is_some_and(|at| now.saturating_duration_since(at) < interval) {
            return None;
        }
        state.read = Some(now);
        let report = self.input(&mut state);
        let lux = state.lux;
        let least = u32::from(set.sensitivity / 100).max(1);
        if state.sent.is_some_and(|last| last.abs_diff(lux) < least) {
            return None;
        }
        state.sent = Some(lux);
        Some(report)
    }

    fn feature(set: Set) -> [u8; 9] {
        let (i, s) = (set.interval_ms.to_le_bytes(), set.sensitivity.to_le_bytes());
        [1, set.reporting, set.power, i[0], i[1], i[2], i[3], s[0], s[1]]
    }
}

fn parse_feature(data: &[u8]) -> Option<Set> {
    match *data {
        [1, reporting, power, a, b, c, d, e, f] => Some(Set {
            reporting,
            power,
            interval_ms: u32::from_le_bytes([a, b, c, d]),
            sensitivity: u16::from_le_bytes([e, f]),
        }),
        _ => None,
    }
}

fn string_desc(s: &str) -> Vec<u8> {
    let mut d = vec![0, 3];
    d.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
    d[0] = d.len() as u8;
    d
}

fn hid_desc() -> [u8; 9] {
    let len = (REPORT_DESC.len() as u16).to_le_bytes();
    [9, 0x21, 0x11, 0x01, 0, 1, 0x22, len[0], len[1]]
}

fn descriptor(kind: u8, index: u8) -> Option<Vec<u8>> {
    Some(match (kind, index) {
        // pid.codes' number for testing, as the gamepad's and touchpad's are.
        (1, _) => vec![18, 1, 0, 2, 0, 0, 0, 64, 0x09, 0x12, 0x03, 0x00, 0, 1, 1, 2, 0, 1],
        (2, _) => {
            let mut d = vec![9, 2, 34, 0, 1, 1, 0, 0xa0, 50, 9, 4, 0, 0, 1, 3, 0, 0, 0];
            d.extend(hid_desc());
            d.extend([7, 5, ENDPOINT, 3, 16, 0, 100]);
            d
        }
        (3, 0) => vec![4, 3, 9, 4],
        (3, 1) => string_desc("notvm"),
        (3, _) => string_desc("Ambient Light Sensor"),
        _ => return None,
    })
}

impl HostDevice for LightSensor {
    fn speed(&self) -> Speed {
        Speed::Full
    }

    fn control(&self, setup: [u8; 8], data: &mut [u8]) -> Outcome {
        let reply = |bytes: &[u8], data: &mut [u8]| {
            let n = bytes.len().min(data.len());
            data[..n].copy_from_slice(&bytes[..n]);
            Outcome::Done(n)
        };
        let [kind, request, index, high, ..] = setup;
        match (kind, request) {
            (0x80, 6) => descriptor(high, index).map_or(Outcome::Stall, |d| reply(&d, data)),
            (0x81, 6) if high == 0x22 => reply(REPORT_DESC, data),
            (0x81, 6) if high == 0x21 => reply(&hid_desc(), data),
            (0x80..=0x82, 0) => reply(&[0, 0], data),
            (0x80, 8) => reply(&[1], data),
            // GET_REPORT: type 1 is input, type 3 a feature.
            (0xa1, 1) if index == 1 && high == 1 => {
                let report = self.input(&mut self.state.lock().unwrap());
                reply(&report, data)
            }
            (0xa1, 1) if index == 1 && high == 3 => reply(&Self::feature(self.state.lock().unwrap().set), data),
            (0x21, 9) if index == 1 && high == 3 => match parse_feature(data) {
                Some(set) => {
                    let mut state = self.state.lock().unwrap();
                    // The next report is sent whatever the light does.
                    (state.set, state.read, state.sent) = (set, None, None);
                    Outcome::Done(data.len())
                }
                None => Outcome::Stall,
            },
            // SET_ADDRESS and SET_CONFIGURATION, the features, SET_IDLE and SET_PROTOCOL.
            (0x00, 5) | (0x00, 9) | (0x00..=0x02, 1 | 3) | (0x21, 10 | 11) => Outcome::Done(0),
            _ => Outcome::Stall,
        }
    }

    fn transfer(&self, endpoint: u8, _: bool, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
        if endpoint != ENDPOINT {
            return Outcome::Stall;
        }
        while !cancelled() {
            if let Some(report) = self.due(Instant::now()) {
                let n = report.len().min(data.len());
                data[..n].copy_from_slice(&report[..n]);
                return Outcome::Done(n);
            }
            std::thread::sleep(self.nap(Instant::now()));
        }
        Outcome::Failed
    }

    fn save(&self) -> Option<Vec<u8>> {
        let mut w = Writer::default();
        w.bytes(b"light");
        w.bytes(&Self::feature(self.state.lock().unwrap().set));
        Some(w.0)
    }

    fn restore(&self, state: &[u8]) -> Result<(), String> {
        let damaged = || "damaged light sensor state".to_string();
        let mut r = Reader::new(state);
        if r.bytes()? != b"light" {
            return Err(damaged());
        }
        let set = parse_feature(r.bytes()?).ok_or_else(damaged)?;
        r.finish()?;
        let mut state = self.state.lock().unwrap();
        (state.set, state.read, state.sent) = (set, None, None);
        Ok(())
    }
}

type CfRef = *const c_void;

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CfRef;
    fn IOServiceGetMatchingService(port: u32, matching: CfRef) -> u32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: CfRef, allocator: CfRef, options: u32) -> CfRef;
    fn IOObjectRelease(object: u32) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(allocator: CfRef, text: *const c_char, encoding: u32) -> CfRef;
    fn CFDictionarySetValue(dictionary: CfRef, key: CfRef, value: CfRef);
    fn CFGetTypeID(object: CfRef) -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(number: CfRef, kind: isize, value: *mut c_void) -> u8;
    fn CFRelease(object: CfRef);
}

fn cf_string(text: &CStr) -> CfRef {
    // SAFETY: a C string, in UTF-8.
    unsafe { CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), 0x0800_0100) }
}

/// The light on the Mac, in lux: the `CurrentLux` property its sensor's driver keeps in the I/O registry, read with
/// IOKit's public calls. The property itself is not documented, so a Mac or a macOS without it gives nothing.
pub fn host_lux() -> Option<u32> {
    let (key, exists) = (cf_string(c"CurrentLux"), cf_string(c"IOPropertyExistsMatch"));
    // SAFETY: the calls of IOKit and Core Foundation as declared; every reference made here is released, and the
    // matching dictionary by IOServiceGetMatchingService.
    unsafe {
        let mut lux = None;
        let matching = IOServiceMatching(c"IOService".as_ptr());
        if !matching.is_null() {
            CFDictionarySetValue(matching, exists, key);
            let service = IOServiceGetMatchingService(0, matching);
            if service != 0 {
                let number = IORegistryEntryCreateCFProperty(service, key, std::ptr::null(), 0);
                if !number.is_null() {
                    let mut value = 0i64;
                    // 4 is kCFNumberSInt64Type.
                    if CFGetTypeID(number) == CFNumberGetTypeID()
                        && CFNumberGetValue(number, 4, (&mut value as *mut i64).cast()) != 0
                    {
                        lux = u32::try_from(value).ok();
                    }
                    CFRelease(number);
                }
                IOObjectRelease(service);
            }
        }
        CFRelease(exists);
        CFRelease(key);
        lux
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    #[test]
    fn what_is_saved_is_pinned() {
        let sensor = sensor(Arc::default());
        sensor.state.lock().unwrap().set = Set { reporting: 1, power: 2, interval_ms: 3, sensitivity: 4 };
        crate::pci::saved::pinned("the light sensor", &sensor.save().unwrap(), (30, 0x53d4_f220_0177_1510));
    }

    fn sensor(lux: Arc<AtomicU32>) -> LightSensor {
        LightSensor::new(Box::new(move || Some(lux.load(Ordering::Relaxed))))
    }

    fn set(s: &LightSensor, reporting: u8, power: u8, sensitivity: u16) {
        let set = Set { reporting, power, interval_ms: 200, sensitivity };
        let mut data = LightSensor::feature(set);
        assert_eq!(s.control([0x21, 9, 1, 3, 0, 0, 9, 0], &mut data), Outcome::Done(9));
    }

    #[test]
    fn a_polled_reading_is_the_macs() {
        let s = sensor(Arc::new(AtomicU32::new(321)));
        let mut data = [0; 16];
        assert_eq!(s.control([0xa1, 1, 1, 1, 0, 0, 16, 0], &mut data), Outcome::Done(7));
        assert_eq!(data[..7], [1, READY, UPDATED, 0x41, 1, 0, 0]);
    }

    #[test]
    fn reports_come_when_asked_for_spaced_out_and_only_on_a_change() {
        let lux = Arc::new(AtomicU32::new(100));
        let s = sensor(lux.clone());
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(s.due(at(0)), None);
        set(&s, ALL_EVENTS, FULL_POWER, 500);
        assert!(s.due(at(0)).is_some());
        lux.store(104, Ordering::Relaxed);
        assert_eq!(s.due(at(300)), None, "less than the 5 lux asked for");
        lux.store(105, Ordering::Relaxed);
        assert!(s.due(at(500)).is_some());
        lux.store(900, Ordering::Relaxed);
        assert_eq!(s.due(at(600)), None, "too soon");
        assert!(s.due(at(700)).is_some());
        set(&s, ALL_EVENTS, 4, 0);
        assert_eq!(s.due(at(5000)), None, "asleep");
    }

    #[test]
    fn steady_light_is_read_no_oftener_than_the_guest_asked() {
        let reads = Arc::new(AtomicU32::new(0));
        let count = reads.clone();
        let s = LightSensor::new(Box::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
            Some(100)
        }));
        set(&s, ALL_EVENTS, FULL_POWER, 0);
        let start = Instant::now();
        for pass in 0..200 {
            s.due(start + Duration::from_millis(pass * 50));
        }
        // Ten seconds at one reading every 200 ms.
        assert_eq!(reads.load(Ordering::Relaxed), 50);
    }

    #[test]
    fn a_guest_that_counts_the_selectors_from_one_is_sent_reports_too() {
        let s = sensor(Arc::new(AtomicU32::new(7)));
        let now = Instant::now();
        // What Linux sets, in its order: off, full power, all events, and off again.
        for (reporting, power, sent) in [(1, 6, false), (1, 2, false), (2, 2, true), (2, 6, false), (1, 6, false)] {
            set(&s, reporting, power, 0);
            assert_eq!(s.due(now).is_some(), sent, "{reporting} {power}");
        }
    }

    #[test]
    fn a_waiting_transfer_sleeps_until_a_report_could_be_due() {
        let s = sensor(Arc::new(AtomicU32::new(1)));
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        assert_eq!(s.nap(start), LONGEST_NAP, "switched off");
        set(&s, ALL_EVENTS, FULL_POWER, 0);
        assert_eq!(s.nap(start), Duration::ZERO, "a report at once");
        s.due(start);
        assert_eq!(s.nap(after(150)), Duration::from_millis(50));
        assert_eq!(s.nap(after(900)), Duration::ZERO);
        set(&s, ALL_EVENTS, 4, 0);
        assert_eq!(s.nap(after(900)), LONGEST_NAP, "asleep");
    }

    #[test]
    fn what_the_guest_set_survives_a_suspend() {
        let lux = Arc::new(AtomicU32::new(1));
        let (before, after) = (sensor(lux.clone()), sensor(lux));
        set(&before, ALL_EVENTS, FULL_POWER, 7);
        after.restore(&before.save().unwrap()).unwrap();
        assert_eq!(after.save(), before.save());
        assert!(after.restore(b"junk").is_err());
    }

    #[test]
    fn the_descriptors_say_their_own_lengths_and_every_collection_is_closed() {
        let config = descriptor(2, 0).unwrap();
        assert_eq!(usize::from(config[2]), config.len());
        assert_eq!(descriptor(1, 0).unwrap().len(), 18);
        let (mut at, mut depth) = (0, 0i32);
        while at < REPORT_DESC.len() {
            let item = REPORT_DESC[at];
            depth += i32::from(item == 0xa1) - i32::from(item == 0xc0);
            at += 1 + [0, 1, 2, 4][usize::from(item & 3)];
        }
        assert_eq!((at, depth), (REPORT_DESC.len(), 0));
    }

    #[test]
    #[ignore = "reads this Mac's own light sensor"]
    fn reads_the_macs_sensor() {
        println!("{:?} lux", host_lux());
    }
}
