//! The sound track of a recording: what the guest plays, as AAC, on the same clock as the pictures. The card hands
//! over its samples as it takes them from the guest; they are made 48 kHz stereo here, placed by when they came, and
//! silence fills the time when nothing plays, so that the track runs for as long as the video.

use super::{dictionary, number, Time};
use objc2::encode::{Encoding, RefEncode};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[link(name = "AVFoundation", kind = "framework")]
extern "C" {
    static AVMediaTypeAudio: &'static AnyObject;
    static AVFormatIDKey: &'static AnyObject;
    static AVSampleRateKey: &'static AnyObject;
    static AVNumberOfChannelsKey: &'static AnyObject;
    static AVEncoderBitRateKey: &'static AnyObject;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    fn CMAudioFormatDescriptionCreate(
        allocator: *const c_void,
        description: *const StreamDescription,
        layout_size: usize,
        layout: *const c_void,
        cookie_size: usize,
        cookie: *const c_void,
        extensions: *const c_void,
        out: *mut *const c_void,
    ) -> i32;
    fn CMBlockBufferCreateWithMemoryBlock(
        allocator: *const c_void,
        memory: *mut c_void,
        length: usize,
        block_allocator: *const c_void,
        source: *const c_void,
        offset: usize,
        data_length: usize,
        flags: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn CMBlockBufferReplaceDataBytes(source: *const c_void, block: *mut c_void, offset: usize, length: usize) -> i32;
    fn CMAudioSampleBufferCreateReadyWithPacketDescriptions(
        allocator: *const c_void,
        data: *mut c_void,
        format: *const c_void,
        samples: isize,
        presentation: Time,
        packets: *const c_void,
        out: *mut *mut SampleBuffer,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(object: *const c_void);
}

/// The rate of the track.
pub const RATE: u32 = 48_000;
/// The track is behind the clock by this much at most while recording, for samples on their way.
const BEHIND: Duration = Duration::from_millis(100);
/// A piece that comes within this of where the last one ended, earlier or later, follows it without a seam: the
/// card's own unevenness. One further off is put where its time says, so the sound never strays further than this.
const SLACK_FRAMES: u64 = RATE as u64 * 35 / 1000;
/// `kAudioFormatLinearPCM` and `kAudioFormatMPEG4AAC`.
const LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
const AAC: u32 = u32::from_be_bytes(*b"aac ");
/// `kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked`.
const SIGNED_PACKED: u32 = 4 | 8;
/// `kCMBlockBufferAssureMemoryNowFlag`.
const MEMORY_NOW: u32 = 1;

/// `AudioStreamBasicDescription`.
#[repr(C)]
struct StreamDescription {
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

/// `CMSampleBuffer`, known only by its address.
#[repr(C)]
pub(super) struct SampleBuffer {
    _opaque: [u8; 0],
}

// SAFETY: the encoding of `CMSampleBufferRef`.
unsafe impl RefEncode for SampleBuffer {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("opaqueCMSampleBuffer", &[]));
}

/// Makes the card's samples, of whatever rate and channels, 48 kHz stereo, by straight lines between them.
#[derive(Default)]
pub(super) struct Resampler {
    /// Where the next sample to make is, in samples of what comes in, from the start of the next piece.
    at: f64,
    last: [i16; 2],
}

impl Resampler {
    pub(super) fn push(&mut self, samples: &[u8], rate: u32, channels: u32, out: &mut Vec<i16>) {
        let channels = channels.max(1) as usize;
        let frames: Vec<[i16; 2]> = samples
            .chunks_exact(2 * channels)
            .map(|frame| {
                let left = i16::from_le_bytes([frame[0], frame[1]]);
                let right = if channels > 1 { i16::from_le_bytes([frame[2], frame[3]]) } else { left };
                [left, right]
            })
            .collect();
        let Some(&end) = frames.last() else { return };
        if rate == RATE {
            out.extend(frames.iter().flatten());
            self.last = end;
            return;
        }
        let step = f64::from(rate.max(1)) / f64::from(RATE);
        let n = frames.len() as f64;
        // Between the last of the piece before (at -1) and the first of this one, and on through it.
        while self.at <= n - 1.0 {
            let below = self.at.floor();
            let part = self.at - below;
            let a = if below < 0.0 { self.last } else { frames[below as usize] };
            let b = frames[((below + 1.0) as usize).min(frames.len() - 1)];
            for c in 0..2 {
                out.push((f64::from(a[c]) * (1.0 - part) + f64::from(b[c]) * part).round() as i16);
            }
            self.at += step;
        }
        self.at -= n;
        self.last = end;
    }
}

/// What the card has played so far and not yet been written: each piece as 48 kHz stereo, with when it came.
pub(super) type Heard = Arc<Mutex<Vec<(Instant, Vec<i16>)>>>;

/// Hear what the guest plays into `heard`, until [`notvm_core::sound::stop_listening`].
pub(super) fn listen(heard: Heard) -> Result<(), String> {
    let mut resampler = Resampler::default();
    let listening = notvm_core::sound::listen(Box::new(move |samples, rate, channels| {
        let mut piece = Vec::new();
        resampler.push(samples, rate, channels, &mut piece);
        if !piece.is_empty() {
            heard.lock().unwrap().push((Instant::now(), piece));
        }
    }));
    if listening {
        Ok(())
    } else {
        Err("the sound is being recorded already".into())
    }
}

/// The audio input of the writer, and what is waiting to go in.
pub(super) struct Track {
    input: Retained<AnyObject>,
    format: *const c_void,
    heard: Heard,
    began: Instant,
    /// Frames given to the writer.
    written: u64,
    /// Samples after those, not given yet.
    waiting: Vec<i16>,
}

impl Track {
    /// The input to add to the writer, before it starts.
    pub(super) fn input() -> Retained<AnyObject> {
        // SAFETY: AVFoundation's own classes and keys.
        unsafe {
            let rate: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithDouble: f64::from(RATE)];
            let settings = dictionary(&[
                (AVFormatIDKey, &number(AAC)),
                (AVSampleRateKey, &rate),
                (AVNumberOfChannelsKey, &number(2)),
                (AVEncoderBitRateKey, &number(128_000)),
            ]);
            let input: Retained<AnyObject> = msg_send![
                class!(AVAssetWriterInput), assetWriterInputWithMediaType: AVMediaTypeAudio,
                outputSettings: &*settings
            ];
            let _: () = msg_send![&*input, setExpectsMediaDataInRealTime: Bool::YES];
            input
        }
    }

    pub(super) fn new(input: Retained<AnyObject>, heard: Heard, began: Instant) -> Result<Track, String> {
        let description = StreamDescription {
            sample_rate: f64::from(RATE),
            format_id: LINEAR_PCM,
            format_flags: SIGNED_PACKED,
            bytes_per_packet: 4,
            frames_per_packet: 1,
            bytes_per_frame: 4,
            channels_per_frame: 2,
            bits_per_channel: 16,
            reserved: 0,
        };
        let mut format = std::ptr::null();
        let null = std::ptr::null();
        // SAFETY: a complete description, and an out pointer to fill.
        let made = unsafe { CMAudioFormatDescriptionCreate(null, &description, 0, null, 0, null, null, &mut format) };
        if made != 0 {
            return Err(format!("the sound's format cannot be described ({made})"));
        }
        Ok(Track { input, format, heard, began, written: 0, waiting: Vec::new() })
    }

    /// The video starts at `began`: what the card played before is not in it.
    pub(super) fn begin_at(&mut self, began: Instant) {
        self.began = began;
        self.heard.lock().unwrap().clear();
    }

    fn frame_at(elapsed: Duration) -> u64 {
        (elapsed.as_secs_f64() * f64::from(RATE)) as u64
    }

    /// Add a piece that came when the track had `came` frames of clock behind it: it was played up to then.
    fn place(&mut self, came: u64, piece: &[i16]) {
        let start = came.saturating_sub(piece.len() as u64 / 2);
        let end = self.written + self.waiting.len() as u64 / 2;
        let mut skip = 0;
        if start > end + SLACK_FRAMES {
            self.silence_to(start);
        } else if start + SLACK_FRAMES < end {
            // Silence or an earlier piece has its time already: left in, it would put all that follows late.
            skip = piece.len().min(2 * (end - start) as usize);
        }
        self.waiting.extend_from_slice(&piece[skip..]);
    }

    /// Take in what the card played since the last time, and give the writer what it is ready for, up to `now`.
    pub(super) fn tend(&mut self, now: Duration) -> Result<(), String> {
        self.take_in();
        // Nothing playing is silence, kept up with the clock so that the track has no holes.
        self.silence_to(Self::frame_at(now.saturating_sub(BEHIND)));
        self.give()
    }

    /// Put what the card played since the last time where its time says.
    fn take_in(&mut self) {
        let pieces = std::mem::take(&mut *self.heard.lock().unwrap());
        for (came, piece) in pieces {
            self.place(Self::frame_at(came.saturating_duration_since(self.began)), &piece);
        }
    }

    fn silence_to(&mut self, frame: u64) {
        let end = self.written + self.waiting.len() as u64 / 2;
        if frame > end {
            self.waiting.resize(self.waiting.len() + 2 * (frame - end) as usize, 0);
        }
    }

    /// Give the writer what is waiting, if it is ready for it.
    fn give(&mut self) -> Result<(), String> {
        if self.waiting.is_empty() {
            return Ok(());
        }
        // SAFETY: the buffers are made the size of what is copied into them, and released once the writer has its
        // own hold on them.
        unsafe {
            let ready: Bool = msg_send![&*self.input, isReadyForMoreMediaData];
            if !ready.as_bool() {
                return Ok(());
            }
            let bytes = self.waiting.len() * 2;
            let null = std::ptr::null();
            let mut block = std::ptr::null_mut();
            let made = CMBlockBufferCreateWithMemoryBlock(
                null,
                std::ptr::null_mut(),
                bytes,
                null,
                null,
                0,
                bytes,
                MEMORY_NOW,
                &mut block,
            );
            if made != 0 {
                return Err(format!("there is no memory for the sound ({made})"));
            }
            CMBlockBufferReplaceDataBytes(self.waiting.as_ptr().cast(), block, 0, bytes);
            let frames = self.waiting.len() as isize / 2;
            let when = Time { value: self.written as i64, timescale: RATE as i32, flags: 1, epoch: 0 };
            let mut sample = std::ptr::null_mut();
            let made = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                null,
                block,
                self.format,
                frames,
                when,
                null,
                &mut sample,
            );
            CFRelease(block);
            if made != 0 {
                return Err(format!("the sound cannot be put in the video ({made})"));
            }
            let added: Bool = msg_send![&*self.input, appendSampleBuffer: sample];
            CFRelease(sample.cast());
            if !added.as_bool() {
                return Err("the sound cannot be put in the video".into());
            }
        }
        self.written += self.waiting.len() as u64 / 2;
        self.waiting.clear();
        Ok(())
    }

    /// Fill the track to `end`, give it all, and say there is no more.
    pub(super) fn finish(&mut self, end: Duration) -> Result<(), String> {
        self.take_in();
        self.silence_to(Self::frame_at(end));
        let waited = Instant::now();
        while !self.waiting.is_empty() && waited.elapsed() < Duration::from_secs(5) {
            self.give()?;
            if !self.waiting.is_empty() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        // SAFETY: the input is done with.
        let _: () = unsafe { msg_send![&*self.input, markAsFinished] };
        Ok(())
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        // SAFETY: the description made in `new`, released once.
        unsafe { CFRelease(self.format) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn a_late_piece_is_put_at_its_time_and_not_after_what_filled_it() {
        let input = Track::input();
        let mut track = Track::new(input, Heard::default(), Instant::now()).unwrap();
        let frames = |track: &Track| track.waiting.len() as u64 / 2;
        // Pieces a little early or late follow one another.
        track.place(480, &[1; 960]);
        track.place(1500, &[2; 960]);
        track.place(1400, &[3; 960]);
        assert_eq!(frames(&track), 1440);
        // After a pause, at its time.
        track.place(48_000, &[4; 960]);
        assert_eq!(frames(&track), 48_000);
        // The card stood still and hands over 100 ms at once, over silence written meanwhile: only the rest is added.
        track.silence_to(52_800);
        track.place(55_200, &[5; 9600]);
        assert_eq!(frames(&track), 55_200);
        assert_eq!(&track.waiting[2 * 52_800..][..2], [5, 5]);
    }

    #[test]
    fn a_sound_that_begins_before_the_stop_is_put_at_its_time() {
        let began = Instant::now();
        let mut track = Track::new(Track::input(), Heard::default(), began).unwrap();
        track.silence_to(48_000);
        // 10 ms of it, over 100 ms after the silence.
        track.heard.lock().unwrap().push((began + Duration::from_millis(1100), vec![7; 960]));
        track.take_in();
        assert_eq!(track.waiting.len(), 2 * 52_800);
        assert_eq!(&track.waiting[2 * 52_320 - 2..][..4], [0, 0, 7, 7]);
    }

    #[test]
    fn samples_are_made_48_khz_stereo() {
        let mut out = Vec::new();
        Resampler::default().push(&bytes(&[1, 2, 3, 4]), RATE, 2, &mut out);
        assert_eq!(out, [1, 2, 3, 4]);
        out.clear();
        Resampler::default().push(&bytes(&[5, 6]), RATE, 1, &mut out);
        assert_eq!(out, [5, 5, 6, 6]);
        // A second at 44.1 kHz, in uneven pieces, is a second at 48 kHz, and a line stays a line.
        let mut resampler = Resampler::default();
        out.clear();
        let ramp: Vec<i16> = (0..44_100).map(|i| (i / 4) as i16).collect();
        for piece in ramp.chunks(441 * 3 + 7) {
            resampler.push(&bytes(piece), 44_100, 1, &mut out);
        }
        let frames = out.len() / 2;
        assert!((47_990..=48_000).contains(&frames), "{frames}");
        for pair in out.chunks(2).skip(1).take(frames - 2) {
            assert_eq!(pair[0], pair[1]);
        }
        let steps = out.chunks(2).map(|p| p[0]).collect::<Vec<_>>();
        assert!(steps.windows(2).all(|w| w[1] >= w[0] && w[1] - w[0] <= 1));
    }
}
