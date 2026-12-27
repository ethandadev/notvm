//! Playback through CoreAudio's Audio Queue. One thread takes samples from the sound card at the speed of the
//! stream, by its own clock; another opens and closes the output, which can be slow; the queue's callback plays what
//! has been taken. The guest therefore never waits for the Mac's output.
//!
//! Recording is the same the other way round: the queue's callback collects what the microphone hears, and a thread
//! hands it to the card at the speed of the stream, silence where there is none. The input is only opened while the
//! guest records, so the Mac's microphone indicator means what it says.
use super::{Command, Format, State};
use notvm_core::sound::{gain_of, muted, volume};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Frames in a buffer, and buffers in flight: about 30 ms of sound is on its way out.
const FRAMES: u32 = 480;
const BUFFERS: usize = 3;

type Queue = *mut c_void;

#[repr(C)]
struct Description {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[repr(C)]
struct Buffer {
    capacity: u32,
    data: *mut u8,
    size: u32,
    user_data: *mut c_void,
    description_capacity: u32,
    descriptions: *mut c_void,
    description_count: u32,
}

type Callback = extern "C" fn(*mut c_void, Queue, *mut Buffer);
type InputCallback = extern "C" fn(*mut c_void, Queue, *mut Buffer, *const c_void, u32, *const c_void);

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioQueueNewOutput(
        format: *const Description,
        callback: Callback,
        user_data: *mut c_void,
        run_loop: *const c_void,
        mode: *const c_void,
        flags: u32,
        queue: *mut Queue,
    ) -> i32;
    fn AudioQueueNewInput(
        format: *const Description,
        callback: InputCallback,
        user_data: *mut c_void,
        run_loop: *const c_void,
        mode: *const c_void,
        flags: u32,
        queue: *mut Queue,
    ) -> i32;
    fn AudioQueueAllocateBuffer(queue: Queue, size: u32, buffer: *mut *mut Buffer) -> i32;
    fn AudioQueueEnqueueBuffer(queue: Queue, buffer: *mut Buffer, count: u32, descriptions: *const c_void) -> i32;
    fn AudioQueueStart(queue: Queue, at: *const c_void) -> i32;
    fn AudioQueueDispose(queue: Queue, immediate: u8) -> i32;
}

/// What has been taken from the card and not yet handed to the queue.
type Ring = Mutex<VecDeque<u8>>;

/// The most that may wait in the ring, and what is left of it when there was more, in milliseconds. Only a slow
/// start of the output or a clock that runs fast fills it up.
const MOST: usize = 100;
const KEPT: usize = 40;

/// Silence put ahead of a stream, in milliseconds, so that small delays do not leave gaps.
const CUSHION: usize = 20;

/// How long the output stays open after a stream stops, so that the next sound does not wait for it to start.
const LINGER: Duration = Duration::from_secs(1);

extern "C" fn fill(user_data: *mut c_void, queue: Queue, buffer: *mut Buffer) {
    // SAFETY: `user_data` is the ring `open` was given, which outlives the queue; the buffer is the queue's own,
    // `capacity` bytes long.
    unsafe {
        let ring = &*(user_data as *const Ring);
        let buffer_ref = &mut *buffer;
        let samples = std::slice::from_raw_parts_mut(buffer_ref.data, buffer_ref.capacity as usize);
        let mut ring = ring.lock().unwrap();
        let ready = ring.len().min(samples.len());
        for (to, from) in samples.iter_mut().zip(ring.drain(..ready)) {
            *to = from;
        }
        samples[ready..].fill(0);
        buffer_ref.size = buffer_ref.capacity;
        AudioQueueEnqueueBuffer(queue, buffer, 0, std::ptr::null());
    }
}

fn describe(format: Format) -> Description {
    let frame = format.channels * 2;
    Description {
        sample_rate: format.rate as f64,
        format_id: u32::from_be_bytes(*b"lpcm"),
        // Signed integers, packed.
        format_flags: 1 << 2 | 1 << 3,
        bytes_per_packet: frame,
        frames_per_packet: 1,
        bytes_per_frame: frame,
        channels_per_frame: format.channels,
        bits_per_channel: 16,
        reserved: 0,
    }
}

extern "C" fn collect(
    user_data: *mut c_void,
    queue: Queue,
    buffer: *mut Buffer,
    _start: *const c_void,
    _packets: u32,
    _descriptions: *const c_void,
) {
    // SAFETY: `user_data` is the ring `listen` was given, which outlives the queue; the buffer is the queue's own,
    // with `size` bytes heard.
    unsafe {
        let ring = &*(user_data as *const Ring);
        let heard = std::slice::from_raw_parts((*buffer).data, (*buffer).size as usize);
        ring.lock().unwrap().extend(heard);
        AudioQueueEnqueueBuffer(queue, buffer, 0, std::ptr::null());
    }
}

/// An input recording into `ring`, or `None` if the Mac cannot. macOS asks the user the first time.
fn listen(ring: &Arc<Ring>, format: Format) -> Option<Queue> {
    let description = describe(format);
    let user_data = Arc::as_ptr(ring) as *mut c_void;
    let mut queue = std::ptr::null_mut();
    let null = std::ptr::null();
    // SAFETY: the description is complete, and the queue is disposed of before `ring` can be dropped.
    unsafe {
        if AudioQueueNewInput(&description, collect, user_data, null, null, 0, &mut queue) != 0 {
            return None;
        }
        for _ in 0..BUFFERS {
            let mut buffer = std::ptr::null_mut();
            if AudioQueueAllocateBuffer(queue, FRAMES * format.channels * 2, &mut buffer) != 0
                || AudioQueueEnqueueBuffer(queue, buffer, 0, null) != 0
            {
                AudioQueueDispose(queue, 1);
                return None;
            }
        }
        if AudioQueueStart(queue, null) != 0 {
            AudioQueueDispose(queue, 1);
            return None;
        }
    }
    Some(queue)
}

/// An output playing from `ring`, or `None` if the Mac cannot play this.
fn open(ring: &Arc<Ring>, format: Format) -> Option<Queue> {
    let frame = format.channels * 2;
    let description = describe(format);
    let user_data = Arc::as_ptr(ring) as *mut c_void;
    let mut queue = std::ptr::null_mut();
    let null = std::ptr::null();
    // SAFETY: the description is complete, and the queue is disposed of before `ring` can be dropped.
    unsafe {
        if AudioQueueNewOutput(&description, fill, user_data, null, null, 0, &mut queue) != 0 {
            return None;
        }
        for _ in 0..BUFFERS {
            let mut buffer = std::ptr::null_mut();
            if AudioQueueAllocateBuffer(queue, FRAMES * frame, &mut buffer) != 0 {
                AudioQueueDispose(queue, 1);
                return None;
            }
            fill(user_data, queue, buffer);
        }
        if AudioQueueStart(queue, null) != 0 {
            AudioQueueDispose(queue, 1);
            return None;
        }
    }
    Some(queue)
}

fn close(output: &mut Option<(Queue, Format)>) {
    close_queue(output.take().map(|(queue, _)| queue));
}

/// The last of `command` and those waiting behind it: only that one still says what the guest wants. Opening a queue
/// takes long, and the guest may start and stop a stream many times meanwhile, so none of those may stay waiting.
fn latest(command: Command, waiting: &Receiver<Command>) -> Command {
    waiting.try_iter().last().unwrap_or(command)
}

/// Open and close the output as streams come and go.
fn run_output(ring: Arc<Ring>, commands: Receiver<Command>) {
    // The first time takes longer than any after it, so get it over with before the guest has anything to play.
    let first = Format { rate: 48000, channels: 2 };
    let mut output = open(&ring, first).map(|queue| (queue, first));
    let mut stopped = Some(Instant::now());
    loop {
        let command = match stopped {
            Some(_) => commands.recv_timeout(Duration::from_millis(100)),
            None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match command.map(|command| latest(command, &commands)) {
            Ok(Command::Start(format)) => {
                stopped = None;
                if output.is_none_or(|(_, open_as)| open_as != format) {
                    close(&mut output);
                    output = open(&ring, format).map(|queue| (queue, format));
                    if output.is_none() {
                        eprintln!("[notvm] cannot play sound through this Mac");
                    }
                }
            }
            Ok(Command::Stop) => stopped = Some(Instant::now()),
            Err(RecvTimeoutError::Timeout) => {
                if stopped.is_some_and(|since| since.elapsed() > LINGER) {
                    close(&mut output);
                    ring.lock().unwrap().clear();
                    stopped = None;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    close(&mut output);
}

/// How long muting, unmuting and a change of volume take at most, in milliseconds: a step in the samples would click.
const FADE: u32 = 10;

/// How loud the Mac is to be: the machine's volume, or nothing while it is muted.
fn loudness() -> f32 {
    if muted() {
        0.0
    } else {
        gain_of(volume())
    }
}

/// Scale `samples` by `gain`, which moves to `to` a little with every frame.
fn fade(samples: &mut [u8], format: Format, gain: &mut f32, to: f32) {
    if *gain == 1.0 && to == 1.0 {
        return;
    }
    let step = 1000.0 / (format.rate.max(1) * FADE) as f32;
    for frame in samples.chunks_exact_mut(format.channels as usize * 2) {
        *gain = if *gain < to { (*gain + step).min(to) } else { (*gain - step).max(to) };
        for sample in frame.as_chunks_mut::<2>().0 {
            *sample = ((i16::from_le_bytes(*sample) as f32 * *gain) as i16).to_le_bytes();
        }
    }
}

/// A stream that is running: since when, and how many of its frames have been taken.
struct Playing {
    format: Format,
    since: Instant,
    taken: u64,
}

fn millisecond(format: Format) -> usize {
    format.rate as usize / 1000 * format.channels as usize * 2
}

/// Start the threads that play what the card is told to.
pub fn spawn(state: Arc<Mutex<State>>, commands: Receiver<Command>) {
    let ring = Arc::new(Ring::default());
    let (to_output, output_commands) = channel();
    let shared = ring.clone();
    std::thread::spawn(move || run_output(shared, output_commands));
    // This one keeps the stream moving at its own speed, whether or not there is an output.
    std::thread::spawn(move || {
        let mut playing: Option<Playing> = None;
        let mut gain = loudness();
        loop {
            let command = match playing {
                Some(_) => commands.recv_timeout(Duration::from_millis(5)),
                None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match command {
                Ok(Command::Start(format)) => {
                    let mut ring = ring.lock().unwrap();
                    if ring.is_empty() {
                        ring.resize(CUSHION * millisecond(format), 0);
                    }
                    playing = Some(Playing { format, since: Instant::now(), taken: 0 });
                    // Muted before the stream began: not even the fade is to be heard.
                    gain = loudness();
                    let _ = to_output.send(Command::Start(format));
                }
                Ok(Command::Stop) => {
                    playing = None;
                    let _ = to_output.send(Command::Stop);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let Some(stream) = &mut playing else { continue };
            let Format { rate, channels } = stream.format;
            let due = (stream.since.elapsed().as_secs_f64() * rate as f64) as u64;
            let frames = (due - stream.taken).min(rate as u64 / 10) as usize;
            stream.taken = due;
            let frame = channels as usize * 2;
            let mut samples = vec![0; frames * frame];
            state.lock().unwrap().pull(&mut samples);
            // For a recording of the screen, if one is made with its sound.
            notvm_core::sound::heard(&samples, rate, channels);
            // After that, so that a recording has the sound of a muted machine.
            fade(&mut samples, stream.format, &mut gain, loudness());
            let millisecond = millisecond(stream.format);
            let mut ring = ring.lock().unwrap();
            ring.extend(samples);
            if ring.len() > MOST * millisecond {
                let excess = ring.len() - KEPT * millisecond;
                ring.drain(..excess / frame * frame);
            }
        }
    });
}

/// A tone in place of the microphone, for trying a guest without listening to the room.
fn tone(samples: &mut [u8], format: Format, from: u64) {
    let frame = format.channels as usize * 2;
    for (i, samples) in samples.chunks_exact_mut(frame).enumerate() {
        let turns = (from + i as u64) as f64 * 440.0 / format.rate as f64;
        let value = ((turns * std::f64::consts::TAU).sin() * 8000.0) as i16;
        samples.as_chunks_mut::<2>().0.iter_mut().for_each(|s| *s = value.to_le_bytes());
    }
}

/// Start the thread that records what the card is told to.
pub fn spawn_capture(state: Arc<Mutex<State>>, commands: Receiver<Command>) {
    std::thread::spawn(move || {
        let ring = Arc::new(Ring::default());
        let test = std::env::var_os("NOTVM_TEST_CAPTURE").is_some();
        let mut input: Option<Queue> = None;
        let mut recording: Option<Playing> = None;
        loop {
            let command = match recording {
                Some(_) => commands.recv_timeout(Duration::from_millis(5)),
                None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match command.map(|command| latest(command, &commands)) {
                Ok(Command::Start(format)) => {
                    // A stop in between may have been passed over.
                    close_queue(input.take());
                    ring.lock().unwrap().clear();
                    if !test {
                        input = listen(&ring, format);
                        if input.is_none() {
                            eprintln!("[notvm] cannot record from this Mac");
                        }
                    }
                    recording = Some(Playing { format, since: Instant::now(), taken: 0 });
                }
                Ok(Command::Stop) => {
                    recording = None;
                    close_queue(input.take());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let Some(stream) = &mut recording else { continue };
            let Format { rate, channels } = stream.format;
            let due = (stream.since.elapsed().as_secs_f64() * rate as f64) as u64;
            let frames = (due - stream.taken).min(rate as u64 / 10) as usize;
            let mut samples = vec![0; frames * channels as usize * 2];
            if test {
                tone(&mut samples, stream.format, stream.taken);
            } else {
                let mut ring = ring.lock().unwrap();
                // A CUSHION behind the microphone, so that its buffers arriving in lumps leaves no gaps.
                let millisecond = millisecond(stream.format);
                if ring.len() > MOST * millisecond {
                    let excess = ring.len() - KEPT * millisecond;
                    ring.drain(..excess / (channels as usize * 2) * (channels as usize * 2));
                }
                let ready = ring.len().min(samples.len());
                for (to, from) in samples.iter_mut().zip(ring.drain(..ready)) {
                    *to = from;
                }
            }
            stream.taken = due;
            state.lock().unwrap().push(&mut samples);
        }
        close_queue(input);
    });
}

fn close_queue(queue: Option<Queue>) {
    if let Some(queue) = queue {
        // SAFETY: made by `open` or `listen`, and disposed of once. Returns when the callback has stopped.
        unsafe { AudioQueueDispose(queue, 1) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muting_fades_to_silence_and_back_without_a_step() {
        let format = Format { rate: 48000, channels: 2 };
        let loud = 10000i16.to_le_bytes().repeat(2 * 960);
        let levels = |samples: &[u8]| samples.as_chunks::<2>().0.iter().map(|&s| i16::from_le_bytes(s)).collect();
        let smooth = |v: &Vec<i16>| v.windows(2).all(|w| (w[0] as i32 - w[1] as i32).abs() <= 30);
        let mut gain = 1.0;
        let mut samples = loud.clone();
        fade(&mut samples, format, &mut gain, 1.0);
        assert_eq!(samples, loud);
        fade(&mut samples, format, &mut gain, 0.0);
        let out: Vec<i16> = levels(&samples);
        assert!(smooth(&out), "a click going out");
        assert!(out[0] > 9900 && out[2 * 500..].iter().all(|&s| s == 0));
        let mut samples = loud.clone();
        fade(&mut samples, format, &mut gain, 1.0);
        let back: Vec<i16> = levels(&samples);
        assert!(smooth(&back), "a click coming back");
        assert!(back[0] < 100 && back[2 * 959] == 10000);
        // Turned down to half: smoothly, and then it stays there.
        let mut samples = loud.clone();
        fade(&mut samples, format, &mut gain, gain_of(50));
        let down: Vec<i16> = levels(&samples);
        assert!(smooth(&down), "a click turning down");
        assert!(down[0] > 9900 && down[2 * 500..].iter().all(|&s| s == 2500));
    }

    #[test]
    fn starts_and_stops_do_not_wait_in_line() {
        let (send, waiting) = channel();
        let format = Format { rate: 44100, channels: 2 };
        for _ in 0..1000 {
            send.send(Command::Stop).unwrap();
            send.send(Command::Start(format)).unwrap();
        }
        assert!(matches!(latest(Command::Stop, &waiting), Command::Start(f) if f == format));
        assert!(waiting.try_recv().is_err());
        assert!(matches!(latest(Command::Stop, &waiting), Command::Stop));
    }
}
