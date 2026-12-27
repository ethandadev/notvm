//! The sound of a laptop's fan at the speed the guest is told it turns at: air (filtered noise) and the hum of the
//! blades. Nothing sounds unless [`play`] is called.
use std::f64::consts::TAU;
use std::ffi::c_void;
use std::sync::Arc;
use std::time::Duration;

pub const RATE: u32 = 44_100;
/// The speed below which a fan is not heard, and the one at which it is loudest.
const QUIET_RPM: f64 = 2400.0;
const LOUD_RPM: f64 = 6000.0;
const BLADES: f64 = 7.0;

pub struct FanNoise {
    /// The speed heard now, which follows the one asked for as a rotor does.
    rpm: f64,
    seed: u32,
    air: f64,
    phase: f64,
}

impl Default for FanNoise {
    fn default() -> FanNoise {
        FanNoise { rpm: QUIET_RPM, seed: 0x2545_f491, air: 0.0, phase: 0.0 }
    }
}

impl FanNoise {
    /// The next samples, mono at [`RATE`], of a fan asked to turn at `rpm`.
    pub fn fill(&mut self, rpm: u32, out: &mut [i16]) {
        for sample in out {
            // About half a second to get most of the way there.
            self.rpm += (f64::from(rpm) - self.rpm) / (0.25 * f64::from(RATE));
            let speed = ((self.rpm - QUIET_RPM) / (LOUD_RPM - QUIET_RPM)).clamp(0.0, 1.0);
            // xorshift32: any noise will do.
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 17;
            self.seed ^= self.seed << 5;
            let white = f64::from(self.seed) / f64::from(u32::MAX) * 2.0 - 1.0;
            // A one-pole low pass, which opens as the fan speeds up.
            self.air += (white - self.air) * (0.04 + 0.12 * speed);
            self.phase = (self.phase + self.rpm / 60.0 * BLADES / f64::from(RATE)).fract();
            let hum = (self.phase * TAU).sin();
            // Quiet even at its loudest: a tenth of full scale.
            let level = speed * speed * 0.1;
            *sample = ((self.air * 0.85 + hum * 0.15) * level * f64::from(i16::MAX)) as i16;
        }
    }
}

#[repr(C)]
struct Format {
    rate: f64,
    id: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

#[repr(C)]
struct Buffer {
    capacity: u32,
    data: *mut c_void,
    size: u32,
    user: *mut c_void,
    packet_capacity: u32,
    packets: *mut c_void,
    packet_count: u32,
}

type Queue = *mut c_void;
type Callback = unsafe extern "C" fn(*mut c_void, Queue, *mut Buffer);

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioQueueNewOutput(
        format: *const Format,
        callback: Callback,
        user: *mut c_void,
        run_loop: *const c_void,
        mode: *const c_void,
        flags: u32,
        queue: *mut Queue,
    ) -> i32;
    fn AudioQueueAllocateBuffer(queue: Queue, bytes: u32, buffer: *mut *mut Buffer) -> i32;
    fn AudioQueueEnqueueBuffer(queue: Queue, buffer: *mut Buffer, packets: u32, descs: *const c_void) -> i32;
    fn AudioQueueStart(queue: Queue, at: *const c_void) -> i32;
    fn AudioQueueDispose(queue: Queue, immediate: u8) -> i32;
}

/// A tenth of a second.
const FRAMES: usize = RATE as usize / 10;

type Speed = Arc<dyn Fn() -> u32 + Send + Sync>;

struct Source {
    noise: FanNoise,
    rpm: Speed,
    /// What the machine's volume makes of it, as far as it has come.
    gain: f32,
}

/// Turn `samples` down to the machine's volume, getting there over one buffer.
fn turn_down(samples: &mut [i16], gain: &mut f32, to: f32) {
    let step = (to - *gain) / samples.len().max(1) as f32;
    for sample in samples {
        *gain += step;
        *sample = (f32::from(*sample) * *gain) as i16;
    }
    *gain = to;
}

fn volume_gain() -> f32 {
    notvm_core::sound::gain_of(notvm_core::sound::volume())
}

unsafe extern "C" fn refill(user: *mut c_void, queue: Queue, buffer: *mut Buffer) {
    // SAFETY: `user` is the Source of this queue, which only the queue's own thread touches once it has started, and
    // the buffer is one of ours, of FRAMES samples.
    unsafe {
        let source = &mut *user.cast::<Source>();
        let samples = std::slice::from_raw_parts_mut((*buffer).data.cast::<i16>(), FRAMES);
        source.noise.fill((source.rpm)(), samples);
        turn_down(samples, &mut source.gain, volume_gain());
        (*buffer).size = (FRAMES * 2) as u32;
        AudioQueueEnqueueBuffer(queue, buffer, 0, std::ptr::null());
    }
}

/// An output that is running, and stops when dropped.
struct Output {
    queue: Queue,
    source: *mut Source,
}

impl Drop for Output {
    fn drop(&mut self) {
        // SAFETY: disposing at once returns only when the queue calls back no more, so the Source is then ours alone.
        unsafe {
            AudioQueueDispose(self.queue, 1);
            drop(Box::from_raw(self.source));
        }
    }
}

impl Output {
    /// Start playing on the Mac's sound output. The error is Core Audio's.
    fn start(rpm: Speed) -> Result<Output, i32> {
        let format = Format {
            rate: f64::from(RATE),
            id: u32::from_be_bytes(*b"lpcm"),
            flags: 4 | 8, // signed integers, packed
            bytes_per_packet: 2,
            frames_per_packet: 1,
            bytes_per_frame: 2,
            channels: 1,
            bits: 16,
            reserved: 0,
        };
        let source = Box::into_raw(Box::new(Source { noise: FanNoise::default(), rpm, gain: volume_gain() }));
        let mut queue: Queue = std::ptr::null_mut();
        // SAFETY: the structures are Core Audio's; the Source lives as long as the queue, which the Output disposes
        // of before it.
        unsafe {
            let status =
                AudioQueueNewOutput(&format, refill, source.cast(), std::ptr::null(), std::ptr::null(), 0, &mut queue);
            if status != 0 {
                drop(Box::from_raw(source));
                return Err(status);
            }
            let output = Output { queue, source };
            for _ in 0..3 {
                let mut buffer = std::ptr::null_mut();
                let status = AudioQueueAllocateBuffer(queue, (FRAMES * 2) as u32, &mut buffer);
                if status != 0 {
                    return Err(status);
                }
                refill(source.cast(), queue, buffer);
            }
            match AudioQueueStart(queue, std::ptr::null()) {
                0 => Ok(output),
                status => Err(status),
            }
        }
    }
}

/// Whether there is to be an output: a running one keeps the Mac from idle sleep, so only while the fan is heard.
#[derive(Default)]
struct Gate {
    looks_left: u8,
}

impl Gate {
    /// Open from the first look at a speed that is heard until, two seconds of looks later, the rotor has run down.
    fn open(&mut self, rpm: u32) -> bool {
        self.looks_left = if f64::from(rpm) > QUIET_RPM { 3 } else { self.looks_left.saturating_sub(1) };
        self.looks_left > 0
    }
}

/// Play the fan on the Mac's sound output whenever it can be heard, asking `rpm` how fast it turns.
pub fn play(rpm: impl Fn() -> u32 + Send + Sync + 'static) {
    let rpm: Speed = Arc::new(rpm);
    std::thread::spawn(move || {
        let (mut gate, mut output) = (Gate::default(), None);
        loop {
            if !gate.open(rpm()) {
                output = None;
            } else if output.is_none() {
                match Output::start(rpm.clone()) {
                    Ok(started) => output = Some(started),
                    Err(e) => return eprintln!("notvm: the fan cannot be heard (Core Audio error {e})"),
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(rpm: u32, n: usize) -> Vec<i16> {
        let mut noise = FanNoise::default();
        let mut out = vec![0; RATE as usize * n];
        noise.fill(rpm, &mut out);
        out
    }

    fn loudness(samples: &[i16]) -> f64 {
        (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / samples.len() as f64).sqrt()
    }

    #[test]
    fn an_idle_fan_is_silent_and_a_fast_one_is_louder_yet_quiet() {
        assert!(seconds(2300, 1).iter().all(|&s| s == 0));
        let (middle, fast) = (seconds(4000, 3), seconds(5600, 3));
        let (middle, fast_loud) = (loudness(&middle[RATE as usize * 2..]), loudness(&fast[RATE as usize * 2..]));
        assert!(middle > 10.0 && fast_loud > middle * 2.0, "{middle} {fast_loud}");
        assert!(fast.iter().all(|&s| s.unsigned_abs() < i16::MAX as u16 / 8));
    }

    #[test]
    fn there_is_no_output_for_a_silent_fan() {
        let mut gate = Gate::default();
        assert!(!gate.open(2300));
        assert!(gate.open(3000));
        assert!(gate.open(2300) && gate.open(2300), "left to run down");
        assert!(!gate.open(2300));
    }

    #[test]
    fn it_winds_up_rather_than_jumping() {
        let out = seconds(5600, 2);
        assert!(loudness(&out[..RATE as usize / 20]) < loudness(&out[RATE as usize..]) / 10.0);
    }

    /// Written to a file, never played: a WAV to listen to if wanted.
    #[test]
    fn writes_to_a_file() {
        let samples = seconds(5000, 1);
        let bytes = samples.len() as u32 * 2;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + bytes).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(RATE.to_le_bytes());
        wav.extend((RATE * 2).to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend(bytes.to_le_bytes());
        wav.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        let path = std::env::temp_dir().join(format!("notvm-fan-{}.wav", std::process::id()));
        std::fs::write(&path, &wav).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 44 + u64::from(bytes));
        std::fs::remove_file(path).unwrap();
    }
}
