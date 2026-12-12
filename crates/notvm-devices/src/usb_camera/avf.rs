//! The Mac's camera through AVFoundation, spoken to with the Objective-C runtime alone.
use super::Frames;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};
use std::ffi::{c_char, c_void};
use std::sync::{Arc, Mutex, OnceLock};

#[link(name = "AVFoundation", kind = "framework")]
extern "C" {
    static AVMediaTypeVideo: &'static AnyObject;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    fn CMSampleBufferGetImageBuffer(sample: *mut c_void) -> *mut c_void;
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: &'static AnyObject;
    static kCVPixelBufferWidthKey: &'static AnyObject;
    static kCVPixelBufferHeightKey: &'static AnyObject;
    fn CVPixelBufferLockBaseAddress(buffer: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(buffer: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(buffer: *mut c_void) -> *const u8;
    fn CVPixelBufferGetBytesPerRow(buffer: *mut c_void) -> usize;
    fn CVPixelBufferGetWidth(buffer: *mut c_void) -> usize;
    fn CVPixelBufferGetHeight(buffer: *mut c_void) -> usize;
}

extern "C" {
    fn dispatch_queue_create(label: *const c_char, attributes: *const c_void) -> *mut AnyObject;
    fn dispatch_release(object: *mut AnyObject);
}

/// `kCVPixelFormatType_422YpCbCr8_yuvs`: YUY2.
const YUY2: u32 = u32::from_be_bytes(*b"yuvs");
const READ_ONLY: u64 = 1;

/// Where the delegate puts pictures. There is one camera, so one place.
static SINK: Mutex<Option<Arc<Frames>>> = Mutex::new(None);

/// `captureOutput:didOutputSampleBuffer:fromConnection:`, on the capture queue.
extern "C" fn captured(_: &AnyObject, _: Sel, _: *mut AnyObject, sample: *mut c_void, _: *mut AnyObject) {
    let Some(frames) = SINK.lock().unwrap().clone() else { return };
    // SAFETY: AVFoundation passes a sample buffer that lives for this call; the pixel buffer is read while locked,
    // row by row within the size and stride it reports.
    unsafe {
        let buffer = CMSampleBufferGetImageBuffer(sample);
        if buffer.is_null() || CVPixelBufferLockBaseAddress(buffer, READ_ONLY) != 0 {
            return;
        }
        let base = CVPixelBufferGetBaseAddress(buffer);
        let (width, height) = (CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer));
        let stride = CVPixelBufferGetBytesPerRow(buffer);
        if !base.is_null() && stride >= width * 2 {
            let mut picture = Vec::with_capacity(width * height * 2);
            for row in 0..height {
                picture.extend_from_slice(std::slice::from_raw_parts(base.add(row * stride), width * 2));
            }
            frames.put(picture);
        }
        CVPixelBufferUnlockBaseAddress(buffer, READ_ONLY);
    }
}

fn delegate_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"NotvmCameraFrames", class!(NSObject)).expect("registered once");
        let method: extern "C" fn(_, _, _, _, _) = captured;
        // SAFETY: the signature is that of the delegate method the selector names.
        unsafe { builder.add_method(sel!(captureOutput:didOutputSampleBuffer:fromConnection:), method) };
        builder.register()
    })
}

/// The camera running: from `start` until this is dropped.
pub struct Session {
    session: Retained<AnyObject>,
    _delegate: Retained<AnyObject>,
    queue: *mut AnyObject,
}

// SAFETY: an AVCaptureSession may be started and stopped from any thread, and the rest is only kept alive.
unsafe impl Send for Session {}

impl Session {
    /// Pictures of `width` by `height` into `frames`. macOS asks the user the first time.
    pub fn start(width: usize, height: usize, frames: Arc<Frames>) -> Option<Session> {
        // SAFETY: messages of AVFoundation's and Foundation's own classes, with the types they declare.
        unsafe {
            let device: Option<Retained<AnyObject>> =
                msg_send![class!(AVCaptureDevice), defaultDeviceWithMediaType: AVMediaTypeVideo];
            let device = device?;
            let none: *mut *mut AnyObject = std::ptr::null_mut();
            let input: Option<Retained<AnyObject>> =
                msg_send![class!(AVCaptureDeviceInput), deviceInputWithDevice: &*device, error: none];
            let input = input?;
            let session: Retained<AnyObject> = msg_send![class!(AVCaptureSession), new];
            let output: Retained<AnyObject> = msg_send![class!(AVCaptureVideoDataOutput), new];

            let settings: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), new];
            for (key, value) in [
                (kCVPixelBufferPixelFormatTypeKey, YUY2 as usize),
                (kCVPixelBufferWidthKey, width),
                (kCVPixelBufferHeightKey, height),
            ] {
                let number: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithUnsignedInteger: value];
                let _: () = msg_send![&*settings, setObject: &*number, forKey: key];
            }
            let _: () = msg_send![&*output, setVideoSettings: &*settings];
            let _: () = msg_send![&*output, setAlwaysDiscardsLateVideoFrames: Bool::YES];

            let can_input: Bool = msg_send![&*session, canAddInput: &*input];
            let can_output: Bool = msg_send![&*session, canAddOutput: &*output];
            if !can_input.as_bool() || !can_output.as_bool() {
                return None;
            }
            let _: () = msg_send![&*session, addInput: &*input];
            *SINK.lock().unwrap() = Some(frames);
            let delegate: Retained<AnyObject> = msg_send![delegate_class(), new];
            let queue = dispatch_queue_create(c"notvm.camera".as_ptr(), std::ptr::null());
            let _: () = msg_send![&*output, setSampleBufferDelegate: &*delegate, queue: queue];
            let _: () = msg_send![&*session, addOutput: &*output];
            let _: () = msg_send![&*session, startRunning];
            Some(Session { session, _delegate: delegate, queue })
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the session started in `start`; the queue was made there and is released once.
        unsafe {
            let _: () = msg_send![&*self.session, stopRunning];
            dispatch_release(self.queue);
        }
        *SINK.lock().unwrap() = None;
    }
}
