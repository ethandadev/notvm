//! Recording the screen to an MP4 file (H.264) with AVFoundation, spoken to through the Objective-C runtime. It reads
//! the framebuffer itself, so it needs no window. There is no sound.
//!
//! The picture is written under another name and given the asked one only when it is whole, without replacing
//! anything that has come to be there meanwhile.
use notvm_core::fb::Framebuffer;
use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use std::ffi::{c_char, c_void, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, sync_channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[link(name = "AVFoundation", kind = "framework")]
extern "C" {
    static AVMediaTypeVideo: &'static AnyObject;
    static AVFileTypeMPEG4: &'static AnyObject;
    static AVVideoCodecKey: &'static AnyObject;
    static AVVideoCodecTypeH264: &'static AnyObject;
    static AVVideoWidthKey: &'static AnyObject;
    static AVVideoHeightKey: &'static AnyObject;
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: &'static AnyObject;
    fn CVPixelBufferCreate(
        allocator: *const c_void,
        width: usize,
        height: usize,
        format: u32,
        attributes: *const c_void,
        out: *mut *mut PixelBuffer,
    ) -> i32;
    fn CVPixelBufferLockBaseAddress(buffer: *mut PixelBuffer, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(buffer: *mut PixelBuffer, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(buffer: *mut PixelBuffer) -> *mut u8;
    fn CVPixelBufferGetBytesPerRow(buffer: *mut PixelBuffer) -> usize;
    fn CVPixelBufferRelease(buffer: *mut PixelBuffer);
}

/// `CVPixelBuffer`, known only by its address.
#[repr(C)]
struct PixelBuffer {
    _opaque: [u8; 0],
}

// SAFETY: the encoding of `CVPixelBufferRef`.
unsafe impl RefEncode for PixelBuffer {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CVBuffer", &[]));
}

/// `kCVPixelFormatType_32BGRA`: the bytes of a `0x00RRGGBB` word in memory.
const BGRA: u32 = u32::from_be_bytes(*b"BGRA");
/// Times are in milliseconds.
const TIMESCALE: i32 = 1000;
/// Between two looks at the screen: 30 pictures a second at most.
const EVERY: Duration = Duration::from_millis(33);
/// The largest picture the H.264 encoder takes. A larger screen is made smaller.
const LARGEST: (u32, u32) = (4096, 2304);

#[repr(C)]
#[derive(Clone, Copy)]
struct Time {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

// SAFETY: the layout and encoding of `CMTime`.
unsafe impl Encode for Time {
    const ENCODING: Encoding =
        Encoding::Struct("?", &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING]);
}

fn at(elapsed: Duration) -> Time {
    // 1 is `kCMTimeFlags_Valid`.
    Time { value: elapsed.as_millis() as i64, timescale: TIMESCALE, flags: 1, epoch: 0 }
}

/// The size of the video for a screen of this size: even on both sides, and no larger than the encoder takes.
fn video_size((width, height): (u32, u32)) -> (u32, u32) {
    let (mut w, mut h) = (width, height);
    if w > LARGEST.0 {
        (w, h) = (LARGEST.0, (u64::from(h) * u64::from(LARGEST.0) / u64::from(w)) as u32);
    }
    if h > LARGEST.1 {
        (w, h) = ((u64::from(w) * u64::from(LARGEST.1) / u64::from(h)) as u32, LARGEST.1);
    }
    ((w & !1).max(2), (h & !1).max(2))
}

/// Put a picture into one of the video's size, as large as fits with its shape kept, with black around it.
fn fit(pixels: &[u32], from: (u32, u32), out: &mut Vec<u32>, to: (u32, u32)) {
    out.clear();
    out.resize(to.0 as usize * to.1 as usize, 0);
    let (fw, fh, tw, th) = (u64::from(from.0), u64::from(from.1), u64::from(to.0), u64::from(to.1));
    // A screen only a pixel larger than the video, as an odd one is, loses the edge rather than being resampled.
    let (w, h) = if (fw == tw || fw == tw + 1) && (fh == th || fh == th + 1) {
        for (row, line) in out.chunks_exact_mut(tw as usize).enumerate() {
            line.copy_from_slice(&pixels[row * fw as usize..][..tw as usize]);
        }
        return;
    } else if tw * fh <= th * fw {
        (tw, (fh * tw / fw).max(1))
    } else {
        ((fw * th / fh).max(1), th)
    };
    let (left, top) = ((tw - w) / 2, (th - h) / 2);
    for y in 0..h {
        let source = &pixels[(y * fh / h * fw) as usize..][..fw as usize];
        let line = &mut out[((y + top) * tw + left) as usize..][..w as usize];
        for (x, pixel) in line.iter_mut().enumerate() {
            *pixel = source[(x as u64 * fw / w) as usize];
        }
    }
}

fn number(value: u32) -> Retained<AnyObject> {
    // SAFETY: makes an NSNumber.
    unsafe { msg_send![class!(NSNumber), numberWithUnsignedInt: value] }
}

fn dictionary(entries: &[(&AnyObject, &AnyObject)]) -> Retained<AnyObject> {
    // SAFETY: a new mutable dictionary, given objects under string keys.
    unsafe {
        let dictionary: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), new];
        for &(key, value) in entries {
            let _: () = msg_send![&*dictionary, setObject: value, forKey: key];
        }
        dictionary
    }
}

/// An `AVAssetWriter` with one video track.
struct Movie {
    writer: Retained<AnyObject>,
    input: Retained<AnyObject>,
    adaptor: Retained<AnyObject>,
    size: (u32, u32),
}

impl Movie {
    fn new(path: &Path, size: (u32, u32)) -> Result<Movie, String> {
        let text = CString::new(path.as_os_str().as_bytes()).map_err(|_| "the file's name holds a zero")?;
        // SAFETY: messages of Foundation's and AVFoundation's own classes, with the types they declare.
        unsafe {
            let string: Option<Retained<AnyObject>> =
                msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()];
            let string = string.ok_or("the file's name is not text")?;
            let url: Retained<AnyObject> = msg_send![class!(NSURL), fileURLWithPath: &*string];
            let mut error: *mut AnyObject = std::ptr::null_mut();
            let writer: Option<Retained<AnyObject>> = msg_send![
                class!(AVAssetWriter), assetWriterWithURL: &*url, fileType: AVFileTypeMPEG4, error: &mut error
            ];
            let writer = writer.ok_or_else(|| describe(error))?;
            let settings = dictionary(&[
                (AVVideoCodecKey, AVVideoCodecTypeH264),
                (AVVideoWidthKey, &number(size.0)),
                (AVVideoHeightKey, &number(size.1)),
            ]);
            let input: Retained<AnyObject> = msg_send![
                class!(AVAssetWriterInput), assetWriterInputWithMediaType: AVMediaTypeVideo,
                outputSettings: &*settings
            ];
            let _: () = msg_send![&*input, setExpectsMediaDataInRealTime: Bool::YES];
            let format = dictionary(&[(kCVPixelBufferPixelFormatTypeKey, &number(BGRA))]);
            let adaptor: Retained<AnyObject> = msg_send![
                class!(AVAssetWriterInputPixelBufferAdaptor),
                assetWriterInputPixelBufferAdaptorWithAssetWriterInput: &*input,
                sourcePixelBufferAttributes: &*format
            ];
            let can: Bool = msg_send![&*writer, canAddInput: &*input];
            if !can.as_bool() {
                return Err("this Mac cannot write a video of that size".into());
            }
            let _: () = msg_send![&*writer, addInput: &*input];
            let started: Bool = msg_send![&*writer, startWriting];
            let movie = Movie { writer, input, adaptor, size };
            if !started.as_bool() {
                return Err(movie.failure());
            }
            let _: () = msg_send![&*movie.writer, startSessionAtSourceTime: at(Duration::ZERO)];
            Ok(movie)
        }
    }

    fn failure(&self) -> String {
        // SAFETY: the writer's error, or nil.
        let error: *mut AnyObject = unsafe { msg_send![&*self.writer, error] };
        describe(error)
    }

    /// Add a picture of the video's size, shown from `when` on. False if the encoder is busy and it was left out.
    fn add(&self, pixels: &[u32], when: Duration) -> Result<bool, String> {
        // SAFETY: the buffer is made of the size of `pixels`, written row by row within its stride while locked,
        // and released once the adaptor has its own hold on it.
        unsafe {
            let ready: Bool = msg_send![&*self.input, isReadyForMoreMediaData];
            if !ready.as_bool() {
                return Ok(false);
            }
            let (width, height) = (self.size.0 as usize, self.size.1 as usize);
            let mut buffer = std::ptr::null_mut();
            if CVPixelBufferCreate(std::ptr::null(), width, height, BGRA, std::ptr::null(), &mut buffer) != 0 {
                return Err("there is no memory for a picture".into());
            }
            CVPixelBufferLockBaseAddress(buffer, 0);
            let (base, stride) = (CVPixelBufferGetBaseAddress(buffer), CVPixelBufferGetBytesPerRow(buffer));
            for (row, line) in pixels.chunks_exact(width).take(height).enumerate() {
                std::ptr::copy_nonoverlapping(line.as_ptr().cast::<u8>(), base.add(row * stride), width * 4);
            }
            CVPixelBufferUnlockBaseAddress(buffer, 0);
            let added: Bool =
                msg_send![&*self.adaptor, appendPixelBuffer: buffer, withPresentationTime: at(when)];
            CVPixelBufferRelease(buffer);
            if added.as_bool() {
                Ok(true)
            } else {
                Err(self.failure())
            }
        }
    }

    fn finish(self, end: Duration) -> Result<(), String> {
        // SAFETY: ends the input and the writer, waiting for the file to be written.
        unsafe {
            let _: () = msg_send![&*self.input, markAsFinished];
            let _: () = msg_send![&*self.writer, endSessionAtSourceTime: at(end)];
            let done: Bool = msg_send![&*self.writer, finishWriting];
            if done.as_bool() {
                Ok(())
            } else {
                Err(self.failure())
            }
        }
    }
}

/// What an `NSError` says.
fn describe(error: *mut AnyObject) -> String {
    if error.is_null() {
        return "the video could not be written".into();
    }
    // SAFETY: an NSError, its description an NSString, whose UTF-8 bytes last as long as it does.
    unsafe {
        let text: Retained<AnyObject> = msg_send![error, localizedDescription];
        let bytes: *const c_char = msg_send![&*text, UTF8String];
        std::ffi::CStr::from_ptr(bytes).to_string_lossy().into_owned()
    }
}

/// Give `part` the name `to`, unless something has it.
fn name_without_replacing(part: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(part, to) {
        Ok(()) => std::fs::remove_file(part),
        // A volume without hard links, such as a FAT stick.
        Err(_) if std::fs::symlink_metadata(to).is_err() => std::fs::rename(part, to),
        Err(e) => Err(e),
    }
}

/// Take pictures of `fb` until told to stop or `length` has passed.
fn film(
    fb: &Framebuffer,
    movie: Movie,
    length: Option<Duration>,
    stop: std::sync::mpsc::Receiver<()>,
) -> Result<(), String> {
    let size = movie.size;
    let began = Instant::now();
    let (mut pixels, mut frame, mut shown) = (Vec::new(), Vec::new(), Vec::new());
    let (mut seen, mut added) = (None, None::<Duration>);
    loop {
        let elapsed = began.elapsed();
        if length.is_some_and(|length| elapsed >= length) {
            break;
        }
        // The first picture is at the start of the video.
        let now = if added.is_none() { Duration::ZERO } else { elapsed };
        // A screen that says it has not changed is not read; one that cannot say is read and compared.
        let changes = fb.changes();
        if added.is_none() || changes.is_none() || changes != seen {
            let from = fb.read_pixels(&mut pixels);
            fit(&pixels, from, &mut frame, size);
            if frame != shown && autoreleasepool(|_| movie.add(&frame, now))? {
                std::mem::swap(&mut frame, &mut shown);
                (added, seen) = (Some(now), changes);
            } else if frame == shown {
                seen = changes;
            }
        }
        let wait = length.map_or(EVERY, |length| EVERY.min(length.saturating_sub(began.elapsed())));
        match stop.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => {}
            _ => break,
        }
    }
    let end = length.map_or(began.elapsed(), |length| length.min(began.elapsed())).max(EVERY);
    // The last picture once more at the end, so that a screen that stood still is shown for all that time.
    let last = end.saturating_sub(EVERY);
    if added.is_some_and(|added| added < last) {
        autoreleasepool(|_| movie.add(&shown, last))?;
    }
    autoreleasepool(|_| movie.finish(end))
}

/// A recording being made.
pub struct Recording {
    stop: Sender<()>,
    thread: JoinHandle<Result<(), String>>,
}

impl Recording {
    /// Record `fb` into the new file `path`, for `length` if one is given.
    pub fn start(fb: Arc<Framebuffer>, path: &Path, length: Option<Duration>) -> Result<Recording, String> {
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
            return Err("the recording is an MP4 file, whose name ends in .mp4".into());
        }
        if std::fs::symlink_metadata(path).is_ok() {
            return Err(format!("{} is there already, and is not written over", path.display()));
        }
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{}.part.mp4", std::process::id()));
        let part = PathBuf::from(name);
        if std::fs::symlink_metadata(&part).is_ok() {
            return Err(format!("{} is in the way", part.display()));
        }
        let (stop, stopped) = channel();
        let (ready, started) = sync_channel(1);
        let path = path.to_path_buf();
        let thread = std::thread::spawn(move || {
            let movie = autoreleasepool(|_| Movie::new(&part, video_size(fb.picture_size())));
            let movie = match movie {
                Ok(movie) => movie,
                Err(why) => {
                    let _ = std::fs::remove_file(&part);
                    let _ = ready.send(Err(why.clone()));
                    return Err(why);
                }
            };
            let _ = ready.send(Ok(()));
            let done = film(&fb, movie, length, stopped).and_then(|()| {
                name_without_replacing(&part, &path)
                    .map_err(|e| format!("the recording is left at {}: {e}", part.display()))
            });
            if let Err(why) = &done {
                eprintln!("notvm: the recording failed: {why}\r");
            }
            done
        });
        match started.recv() {
            Ok(Ok(())) => Ok(Recording { stop, thread }),
            Ok(Err(why)) => Err(why),
            Err(_) => Err("the recording could not be started".into()),
        }
    }

    pub fn finished(&self) -> bool {
        self.thread.is_finished()
    }

    /// End it now, and wait for the file.
    pub fn stop(self) -> Result<(), String> {
        let _ = self.stop.send(());
        self.thread.join().unwrap_or_else(|_| Err("the recording stopped unexpectedly".into()))
    }
}

/// The recording of this process's machine: there is one screen, and one recording of it at a time.
static CURRENT: Mutex<Option<Recording>> = Mutex::new(None);

pub fn begin(fb: Arc<Framebuffer>, path: &Path, length: Option<Duration>) -> Result<(), String> {
    let mut current = CURRENT.lock().unwrap();
    if current.as_ref().is_some_and(|recording| !recording.finished()) {
        return Err("a recording is being made already; stop it first".into());
    }
    *current = Some(Recording::start(fb, path, length)?);
    Ok(())
}

/// Stop the recording and say how it went.
pub fn end() -> Result<(), String> {
    let recording = CURRENT.lock().unwrap().take().ok_or("nothing is being recorded")?;
    recording.stop()
}

/// Before the process ends: a recording that is not finished cannot be played.
pub fn finish() {
    let _ = end();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("notvm-record-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// What `ffprobe` says of the file's video, if it is installed.
    fn probe(path: &Path) -> Option<String> {
        let ffprobe = ["/opt/homebrew/bin/ffprobe", "/usr/local/bin/ffprobe"].into_iter().find(|p| Path::new(p).exists());
        let out = std::process::Command::new(ffprobe?)
            .args(["-v", "error", "-count_frames", "-show_entries"])
            .args(["stream=codec_name,width,height,nb_read_frames:format=duration", "-of", "default=nw=1"])
            .arg(path)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        Some(String::from_utf8(out.stdout).unwrap())
    }

    fn value<'a>(probed: &'a str, key: &str) -> &'a str {
        probed.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).unwrap()
    }

    #[test]
    fn a_changing_screen_is_recorded_to_a_file_that_plays() {
        let dir = scratch("plays");
        let path = dir.join("screen.mp4");
        let fb = Arc::new(Framebuffer::new(321, 240));
        fb.write_scanout(0, 0, 321, &vec![0x00ff_0000; 321 * 240]);
        let recording = Recording::start(fb.clone(), &path, None).unwrap();
        for step in 0..10u32 {
            std::thread::sleep(Duration::from_millis(60));
            fb.write_scanout(step * 16, 0, 16, &[0x0000_ff00; 16 * 16]);
        }
        // The screen changes size part way: the video keeps its own.
        fb.set_picture_size(640, 200);
        fb.write_scanout(0, 0, 640, &vec![0x0000_00ff; 640 * 200]);
        std::thread::sleep(Duration::from_millis(400));
        assert!(!path.exists(), "not there until it is whole");
        recording.stop().unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
        if let Some(probed) = probe(&path) {
            assert_eq!(value(&probed, "codec_name"), "h264");
            assert_eq!((value(&probed, "width"), value(&probed, "height")), ("320", "240"));
            assert!(value(&probed, "nb_read_frames").parse::<u32>().unwrap() >= 8, "{probed}");
            assert!(value(&probed, "duration").parse::<f64>().unwrap() >= 0.9, "{probed}");
        }
        // The colours come out as they went in: the first picture is red.
        let ffmpeg = ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"].into_iter().find(|p| Path::new(p).exists());
        if let Some(ffmpeg) = ffmpeg {
            let out = std::process::Command::new(ffmpeg)
                .args(["-v", "error", "-i"])
                .arg(&path)
                .args(["-frames:v", "1", "-vf", "crop=2:2:100:100", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
                .output()
                .unwrap();
            let [r, g, b] = out.stdout[..3] else { panic!("no picture") };
            assert!(r > 180 && g < 80 && b < 80, "{r} {g} {b}");
        }
        // Never written over.
        assert!(Recording::start(fb, &path, None).err().unwrap().contains("already"));
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_still_screen_is_recorded_for_the_time_asked() {
        let dir = scratch("still");
        let path = dir.join("still.mp4");
        // A screen the guest draws into itself, which cannot say when it changes.
        let fb = Arc::new(Framebuffer::new(64, 64));
        let recording = Recording::start(fb, &path, Some(Duration::from_secs(1))).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !recording.finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(recording.finished() && path.exists(), "it ends by itself");
        recording.stop().unwrap();
        if let Some(probed) = probe(&path) {
            let seconds = value(&probed, "duration").parse::<f64>().unwrap();
            assert!((0.9..1.2).contains(&seconds), "{probed}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_appears_meanwhile_is_left_alone_and_so_is_the_recording() {
        let dir = scratch("race");
        let path = dir.join("taken.mp4");
        let recording = Recording::start(Arc::new(Framebuffer::new(64, 64)), &path, None).unwrap();
        std::fs::write(&path, "someone's film").unwrap();
        let said = recording.stop().unwrap_err();
        assert!(said.contains("left at"), "{said}");
        assert_eq!(std::fs::read(&path).unwrap(), b"someone's film");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        assert!(Recording::start(Arc::new(Framebuffer::new(64, 64)), &dir.join("a.mov"), None).is_err());
        let nowhere = dir.join("no-such-folder/a.mp4");
        assert!(Recording::start(Arc::new(Framebuffer::new(64, 64)), &nowhere, None).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pictures_are_fitted_to_the_video() {
        assert_eq!(video_size((321, 240)), (320, 240));
        assert_eq!(video_size((6144, 3456)), (4096, 2304));
        let mut out = Vec::new();
        fit(&[1, 2, 3, 4, 5, 6], (3, 2), &mut out, (2, 2));
        assert_eq!(out, [1, 2, 4, 5]);
        // Wider than the video: black above and below.
        fit(&[7; 8], (4, 2), &mut out, (2, 4));
        assert_eq!(out, [0, 0, 7, 7, 0, 0, 0, 0]);
    }
}
