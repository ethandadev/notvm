//! Playback through CoreAudio's Audio Queue. One thread takes samples from the sound card at the speed of the
//! stream, by its own clock; another opens and closes the output, which can be slow; the queue's callback plays what
//! has been taken. The guest therefore never waits for the Mac's output.
use super::{Command, Format, State};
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

/// An output playing from `ring`, or `None` if the Mac cannot play this.
fn open(ring: &Arc<Ring>, format: Format) -> Option<Queue> {
    let frame = format.channels * 2;
    let description = Description {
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
    };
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
    if let Some((queue, _)) = output.take() {
        // SAFETY: made by `open`, and disposed of once. Returns when the callback has stopped.
        unsafe { AudioQueueDispose(queue, 1) };
    }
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
        match command {
            Ok(Command::Play(format)) => {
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
        loop {
            let command = match playing {
                Some(_) => commands.recv_timeout(Duration::from_millis(5)),
                None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match command {
                Ok(Command::Play(format)) => {
                    let mut ring = ring.lock().unwrap();
                    if ring.is_empty() {
                        ring.resize(CUSHION * millisecond(format), 0);
                    }
                    playing = Some(Playing { format, since: Instant::now(), taken: 0 });
                    let _ = to_output.send(Command::Play(format));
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
