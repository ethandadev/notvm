//! A USB webcam of the video class, which Linux and Windows drive with the drivers they come with. It presents itself
//! as a laptop's built-in camera and shows what the Mac's camera sees, as uncompressed YUY2.
//!
//! It streams on a bulk endpoint, which the class allows and both drivers handle: each transfer is one payload, a
//! two-byte header and the next piece of the frame.
mod avf;

use crate::xhci::host::{HostDevice, Outcome, Speed};
use notvm_core::state::{damaged, Reader, Writer};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The sizes offered, the first being the one a guest starts with.
const SIZES: [(u16, u16); 2] = [(1280, 720), (640, 480)];
/// Thirty frames a second, in the class's units of 100 ns.
const INTERVAL: u32 = 333_333;
/// The most one transfer carries, header included. It is what Linux asks for at once on a high-speed endpoint.
const PAYLOAD: usize = 16 * 1024;
const HEADER: usize = 2;
const ENDPOINT: u8 = 0x81;
/// The camera is let go, and its light goes out, this long after the guest last asked for a picture.
const IDLE: Duration = Duration::from_secs(2);

/// The class's requests, and the two controls of the streaming interface.
const SET_CUR: u8 = 0x01;
const GET_CUR: u8 = 0x81;
const GET_MIN: u8 = 0x82;
const GET_MAX: u8 = 0x83;
const GET_LEN: u8 = 0x85;
const GET_INFO: u8 = 0x86;
const GET_DEF: u8 = 0x87;
const PROBE: u8 = 1;
const COMMIT: u8 = 2;

/// The newest picture the camera has taken.
#[derive(Default)]
pub struct Frames {
    newest: Mutex<(u64, Arc<Vec<u8>>)>,
    arrived: Condvar,
}

impl Frames {
    fn put(&self, frame: Vec<u8>) {
        let mut newest = self.newest.lock().unwrap();
        *newest = (newest.0 + 1, Arc::new(frame));
        self.arrived.notify_all();
    }

    /// A picture newer than number `than`, if one comes within `wait`.
    fn after(&self, than: u64, wait: Duration) -> Option<(u64, Arc<Vec<u8>>)> {
        let newest = self.newest.lock().unwrap();
        let (newest, _) = self.arrived.wait_timeout_while(newest, wait, |n| n.0 <= than).unwrap();
        (newest.0 > than).then(|| (newest.0, newest.1.clone()))
    }
}

/// Where pictures come from while the guest is looking; dropping it lets the source go.
enum Source {
    Mac(#[allow(dead_code)] avf::Session),
    /// Moving colour bars, for trying a guest without looking at the room.
    Test(#[allow(dead_code)] Arc<()>),
}

#[derive(Default)]
struct Stream {
    /// Which of `SIZES`, as the guest last set it up.
    size: usize,
    source: Option<Source>,
    /// The picture being sent and how much of it has gone.
    frame: Arc<Vec<u8>>,
    sent: usize,
    number: u64,
    /// Flips with every picture, which is how the guest tells them apart.
    odd: bool,
    asked: Option<Instant>,
    /// Whether a thread is watching for the guest to stop asking. One is enough, however often the guest starts the
    /// camera again.
    watched: bool,
}

pub struct UsbCamera {
    stream: Arc<Mutex<Stream>>,
    frames: Arc<Frames>,
    test: bool,
}

fn bars(width: usize, height: usize, shift: usize) -> Vec<u8> {
    // White, yellow, cyan, green, magenta, red, blue and black, as Y, U, V.
    const COLOURS: [(u8, u8, u8); 8] = [
        (235, 128, 128),
        (210, 16, 146),
        (170, 166, 16),
        (145, 54, 34),
        (106, 202, 222),
        (81, 90, 240),
        (41, 240, 110),
        (16, 128, 128),
    ];
    let row: Vec<u8> = (0..width / 2)
        .flat_map(|pair| {
            let (y, u, v) = COLOURS[((pair * 2 + shift) % width) * 8 / width];
            [y, u, y, v]
        })
        .collect();
    row.repeat(height)
}

fn descriptor_word(d: &mut Vec<u8>, value: u32) {
    d.extend_from_slice(&value.to_le_bytes());
}

fn string(text: &str) -> Vec<u8> {
    let mut d = vec![0, 3];
    text.encode_utf16().for_each(|u| d.extend_from_slice(&u.to_le_bytes()));
    d[0] = d.len() as u8;
    d
}

fn device_descriptor() -> Vec<u8> {
    // USB 2.0; the class codes of a device whose functions are grouped by association descriptors.
    let mut d = vec![18, 1, 0x00, 0x02, 0xef, 0x02, 0x01, 64];
    for word in [0x04f2u16, 0xb6d9, 0x0015] {
        d.extend_from_slice(&word.to_le_bytes());
    }
    d.extend_from_slice(&[1, 2, 0, 1]);
    d
}

fn configuration_descriptor() -> Vec<u8> {
    let mut d = vec![9, 2, 0, 0, 2, 1, 0, 0x80, 250];
    // One function of video: a control interface and a streaming one.
    d.extend_from_slice(&[8, 11, 0, 2, 0x0e, 0x03, 0, 0]);
    d.extend_from_slice(&[9, 4, 0, 0, 0, 0x0e, 0x01, 0, 0]);
    // Class 1.0; 40 bytes of these; a 48 MHz clock; streaming is interface 1.
    d.extend_from_slice(&[13, 0x24, 1, 0x00, 0x01, 40, 0]);
    descriptor_word(&mut d, 48_000_000);
    d.extend_from_slice(&[1, 1]);
    // Terminal 1 is a camera; terminal 2 carries what it sees to USB.
    d.extend_from_slice(&[18, 0x24, 2, 1, 0x01, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0]);
    d.extend_from_slice(&[9, 0x24, 3, 2, 0x01, 0x01, 0, 1, 0]);
    d.extend_from_slice(&[9, 4, 1, 0, 1, 0x0e, 0x02, 0, 0]);
    let total = (14 + 27 + 30 * SIZES.len() + 6) as u16;
    d.extend_from_slice(&[14, 0x24, 1, 1, total as u8, (total >> 8) as u8, ENDPOINT, 0, 2, 0, 0, 0, 1, 0]);
    // Uncompressed YUY2, 16 bits a pixel.
    d.extend_from_slice(&[27, 0x24, 4, 1, SIZES.len() as u8]);
    d.extend_from_slice(b"YUY2\x00\x00\x10\x00\x80\x00\x00\xaa\x00\x38\x9b\x71");
    d.extend_from_slice(&[16, 1, 0, 0, 0, 0]);
    for (i, &(width, height)) in SIZES.iter().enumerate() {
        let bytes = width as u32 * height as u32 * 2;
        d.extend_from_slice(&[30, 0x24, 5, i as u8 + 1, 0]);
        d.extend_from_slice(&width.to_le_bytes());
        d.extend_from_slice(&height.to_le_bytes());
        for word in [bytes * 8 * 30, bytes * 8 * 30, bytes, INTERVAL] {
            descriptor_word(&mut d, word);
        }
        d.push(1);
        descriptor_word(&mut d, INTERVAL);
    }
    d.extend_from_slice(&[6, 0x24, 13, 1, 1, 4]);
    // The bulk endpoint the pictures go out of.
    d.extend_from_slice(&[7, 5, ENDPOINT, 0x02, 0x00, 0x02, 0]);
    let length = d.len() as u16;
    d[2..4].copy_from_slice(&length.to_le_bytes());
    d
}

/// What the probe and commit controls hold for size `size`.
fn settings(size: usize) -> Vec<u8> {
    let (width, height) = SIZES[size];
    let mut d = vec![0, 0, 1, size as u8 + 1];
    descriptor_word(&mut d, INTERVAL);
    d.extend_from_slice(&[0; 10]);
    descriptor_word(&mut d, width as u32 * height as u32 * 2);
    descriptor_word(&mut d, PAYLOAD as u32);
    d
}

impl UsbCamera {
    pub fn new() -> UsbCamera {
        let test = std::env::var_os("NOTVM_TEST_CAPTURE").is_some();
        UsbCamera { stream: Arc::default(), frames: Arc::default(), test }
    }

    /// Start taking pictures, and keep watch so that the camera is let go when the guest stops asking for them.
    fn open(&self, stream: &mut Stream) {
        let (width, height) = SIZES[stream.size];
        stream.source = if self.test {
            let alive = Arc::new(());
            let (frames, watching) = (self.frames.clone(), Arc::downgrade(&alive));
            let drawing = std::thread::Builder::new().name("camera-bars".into()).spawn(move || {
                let start = Instant::now();
                for number in 1.. {
                    if watching.upgrade().is_none() {
                        break;
                    }
                    frames.put(bars(width as usize, height as usize, number as usize * 8));
                    std::thread::sleep(
                        (start + Duration::from_nanos(INTERVAL as u64 * 100) * number)
                            .saturating_duration_since(Instant::now()),
                    );
                }
            });
            drawing.is_ok().then_some(Source::Test(alive))
        } else {
            let session = avf::Session::start(width as usize, height as usize, self.frames.clone());
            if session.is_none() {
                eprintln!("[notvm] cannot use this Mac's camera");
            }
            session.map(Source::Mac)
        };
        if stream.watched {
            return;
        }
        let shared = Arc::downgrade(&self.stream);
        let watching = std::thread::Builder::new().name("camera-watch".into()).spawn(move || loop {
            std::thread::sleep(Duration::from_millis(250));
            let Some(shared) = shared.upgrade() else { return };
            let mut stream = shared.lock().unwrap();
            if stream.asked.is_none_or(|at| at.elapsed() > IDLE) {
                stream.source = None;
            }
            if stream.source.is_none() {
                stream.watched = false;
                return;
            }
        });
        stream.watched = watching.is_ok();
        if !stream.watched {
            // Nothing would let the camera go again.
            stream.source = None;
        }
    }

    fn descriptor(&self, kind: u8, index: u8) -> Option<Vec<u8>> {
        match (kind, index) {
            (1, _) => Some(device_descriptor()),
            (2, _) => Some(configuration_descriptor()),
            (3, 0) => Some(vec![4, 3, 0x09, 0x04]),
            (3, 1) => Some(string("Chicony Electronics Co.,Ltd.")),
            (3, 2) => Some(string("Integrated Camera")),
            _ => None,
        }
    }
}

impl Default for UsbCamera {
    fn default() -> UsbCamera {
        UsbCamera::new()
    }
}

impl HostDevice for UsbCamera {
    fn speed(&self) -> Speed {
        Speed::High
    }

    // How the guest set it up. The Mac's camera is opened again when the guest next asks for a picture.
    fn save(&self) -> Option<Vec<u8>> {
        let stream = self.stream.lock().unwrap();
        let mut w = Writer::default();
        w.bytes(b"camera");
        w.u8(stream.size as u8);
        w.bool(stream.odd);
        Some(w.0)
    }

    fn restore(&self, state: &[u8]) -> Result<(), String> {
        let mut r = Reader::new(state);
        if r.bytes()? != b"camera" {
            return Err(damaged());
        }
        let (size, odd) = (r.u8()? as usize, r.bool()?);
        r.finish()?;
        if size >= SIZES.len() {
            return Err(damaged());
        }
        let mut stream = self.stream.lock().unwrap();
        (stream.size, stream.odd) = (size, odd);
        Ok(())
    }

    fn control(&self, setup: [u8; 8], data: &mut [u8]) -> Outcome {
        let reply = |bytes: &[u8], data: &mut [u8]| {
            let n = bytes.len().min(data.len());
            data[..n].copy_from_slice(&bytes[..n]);
            Outcome::Done(n)
        };
        let [kind, request, _, control, interface, ..] = setup;
        match (kind, request) {
            (0x80, 6) => match self.descriptor(setup[3], setup[2]) {
                Some(d) => reply(&d, data),
                None => Outcome::Stall,
            },
            (0x80..=0x82, 0) => reply(&[0, 0], data),
            (0x80, 8) => reply(&[1], data),
            // GET_INTERFACE.
            (0x81, 10) => reply(&[0], data),
            // Clearing a halt on the endpoint is how Linux ends a bulk stream.
            (0x02, 1) => {
                self.stream.lock().unwrap().source = None;
                Outcome::Done(0)
            }
            // SET_ADDRESS, SET_CONFIGURATION, SET_INTERFACE and the other features.
            (0x00, 5) | (0x00, 9) | (0x01, 11) | (0x00..=0x01, 1) => Outcome::Done(0),
            (0x21, SET_CUR) if interface == 1 && (control == PROBE || control == COMMIT) => {
                let mut stream = self.stream.lock().unwrap();
                let size = data.get(3).map_or(1, |&i| i as usize).clamp(1, SIZES.len()) - 1;
                if size != stream.size {
                    stream.source = None;
                }
                stream.size = size;
                if control == COMMIT {
                    // A new stream starts at the start of a picture.
                    stream.sent = stream.frame.len();
                }
                Outcome::Done(data.len())
            }
            (0xa1, _) if interface == 1 && (control == PROBE || control == COMMIT) => {
                let size = self.stream.lock().unwrap().size;
                match request {
                    GET_CUR | GET_MIN | GET_MAX => reply(&settings(size), data),
                    GET_DEF => reply(&settings(0), data),
                    GET_LEN => reply(&[26, 0], data),
                    GET_INFO => reply(&[3], data),
                    _ => Outcome::Stall,
                }
            }
            _ => Outcome::Stall,
        }
    }

    fn transfer(&self, endpoint: u8, _: bool, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
        if endpoint != ENDPOINT || data.len() <= HEADER {
            return Outcome::Stall;
        }
        loop {
            if cancelled() {
                return Outcome::Failed;
            }
            let number = {
                let mut stream = self.stream.lock().unwrap();
                stream.asked = Some(Instant::now());
                if stream.source.is_none() {
                    self.open(&mut stream);
                }
                if stream.sent < stream.frame.len() {
                    let n = (data.len().min(PAYLOAD) - HEADER).min(stream.frame.len() - stream.sent);
                    let last = stream.sent + n == stream.frame.len();
                    // Header length; then the picture's parity, whether this ends it, and "the header ends here".
                    data[0] = HEADER as u8;
                    data[1] = 0x80 | stream.odd as u8 | (last as u8) << 1;
                    data[HEADER..HEADER + n].copy_from_slice(&stream.frame[stream.sent..stream.sent + n]);
                    stream.sent += n;
                    return Outcome::Done(HEADER + n);
                }
                stream.number
            };
            // Waited for without the lock, which control requests need.
            if let Some((number, frame)) = self.frames.after(number, Duration::from_millis(20)) {
                let mut stream = self.stream.lock().unwrap();
                let (width, height) = SIZES[stream.size];
                stream.number = number;
                // One left over from another size is no use.
                if frame.len() == width as usize * height as usize * 2 {
                    (stream.frame, stream.sent) = (frame, 0);
                    stream.odd = !stream.odd;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        let camera = UsbCamera { stream: Arc::default(), frames: Arc::default(), test: true };
        {
            let mut stream = camera.stream.lock().unwrap();
            (stream.size, stream.odd) = (1, true);
        }
        crate::pci::saved::pinned("the camera", &camera.save().unwrap(), (16, 0xd187_8de2_2e29_e4fa));
    }

    fn ask(camera: &UsbCamera, setup: [u8; 8], data: &mut [u8]) -> usize {
        match camera.control(setup, data) {
            Outcome::Done(n) => n,
            other => panic!("{setup:?}: {other:?}"),
        }
    }

    #[test]
    fn descriptors_add_up() {
        let d = configuration_descriptor();
        assert_eq!(u16::from_le_bytes([d[2], d[3]]) as usize, d.len());
        let mut at = 0;
        while at < d.len() {
            assert!(d[at] >= 2, "a descriptor at {at} has no length");
            at += d[at] as usize;
        }
        assert_eq!(at, d.len());
        assert_eq!(device_descriptor().len(), 18);
        assert_eq!(settings(0).len(), 26);
    }

    #[test]
    fn streams_whole_pictures() {
        let camera = UsbCamera { stream: Arc::default(), frames: Arc::default(), test: true };
        let mut probe = settings(1);
        ask(&camera, [0x21, SET_CUR, 0, PROBE, 1, 0, 26, 0], &mut probe);
        ask(&camera, [0x21, SET_CUR, 0, COMMIT, 1, 0, 26, 0], &mut probe);
        let mut current = [0; 26];
        ask(&camera, [0xa1, GET_CUR, 0, COMMIT, 1, 0, 26, 0], &mut current);
        assert_eq!(current[3], 2);
        let mut parity = Vec::new();
        for _ in 0..2 {
            let mut total = 0;
            loop {
                let mut data = vec![0; PAYLOAD];
                let Outcome::Done(n) = camera.transfer(ENDPOINT, false, &mut data, &|| false) else { panic!() };
                assert_eq!(data[0], 2);
                total += n - HEADER;
                if data[1] & 2 != 0 {
                    parity.push(data[1] & 1);
                    break;
                }
            }
            assert_eq!(total, 640 * 480 * 2);
        }
        assert_ne!(parity[0], parity[1]);
        ask(&camera, [0x02, 1, 0, 0, ENDPOINT, 0, 0, 0], &mut []);
        assert!(camera.stream.lock().unwrap().source.is_none());
    }

    #[test]
    fn a_camera_started_again_and_again_is_watched_by_one_thread() {
        let camera = UsbCamera { stream: Arc::default(), frames: Arc::default(), test: true };
        for _ in 0..50 {
            assert!(matches!(camera.transfer(ENDPOINT, false, &mut [0; PAYLOAD], &|| false), Outcome::Done(_)));
            ask(&camera, [0x02, 1, 0, 0, ENDPOINT, 0, 0, 0], &mut []);
        }
        // What each of them holds of the camera.
        assert_eq!(Arc::weak_count(&camera.stream), 1);
        // It ends with the camera, and the next start has one again.
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(Arc::weak_count(&camera.stream), 0);
        assert!(matches!(camera.transfer(ENDPOINT, false, &mut [0; PAYLOAD], &|| false), Outcome::Done(_)));
        assert_eq!(Arc::weak_count(&camera.stream), 1);
    }

    #[test]
    fn survives_anything_the_guest_does() {
        use crate::fuzz::Rng;
        let camera = UsbCamera { stream: Arc::default(), frames: Arc::default(), test: true };
        let mut rng = Rng::new(7);
        for _ in 0..20_000 {
            let mut setup = (rng.value()).to_le_bytes();
            if rng.below(2) == 0 {
                setup[0] = [0x21, 0xa1, 0x80][rng.below(3) as usize];
                (setup[3], setup[4]) = (rng.below(4) as u8, rng.below(3) as u8);
            }
            camera.control(setup, &mut vec![rng.below(256) as u8; rng.below(64) as usize]);
        }
    }
}
