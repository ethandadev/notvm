//! Touch ID as the finger the guest's fingerprint reader waits for (see [`crate::usb_fingerprint`]).
//!
//! The Mac is asked through `LocalAuthentication`, which answers success or failure and nothing else: no template, no
//! image, no name of a finger. The policy is the one with biometrics only, so the Mac's password is no way to get a
//! match, and the prompt's fallback button is taken away.
use crate::usb_fingerprint::{Finger, Prompt};
use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use std::ffi::{c_char, CString};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the system shows the person.
pub const REASON: &str = "Unlock this machine's fingerprint reader";

/// How long a prompt may stay up before it is taken down and counts as no match.
const PROMPT_LIFE: Duration = Duration::from_secs(60);
/// How soon after a prompt that did not succeed the next request is turned down without showing anything: a guest
/// that asks over and over (a login loop) is not to cover the Mac's screen with prompts.
pub const COOLDOWN: Duration = Duration::from_secs(3);

/// Something that can ask the person to touch the sensor.
pub trait Authenticator: Send + Sync {
    /// Ask; true if the person was recognised. `abandoned` turns true when the answer is no longer wanted (the guest
    /// gave up, or `ctl` answered): the prompt is to be taken down.
    fn authenticate(&self, reason: &str, abandoned: &dyn Fn() -> bool) -> bool;
}

/// The prompt for the finger reader: each wait of the guest's gets one, one at a time, and the person is not asked
/// again for [`COOLDOWN`] after a refusal.
pub fn prompt(auth: Arc<dyn Authenticator>, cooldown: Duration) -> Prompt {
    let one_at_a_time = Arc::new(Mutex::new(None::<Instant>));
    Arc::new(move |finger: Finger, id: u64| {
        let (auth, last) = (auth.clone(), one_at_a_time.clone());
        std::thread::spawn(move || {
            let mut last = last.lock().unwrap();
            if !finger.waiting(id) {
                return;
            }
            if last.is_some_and(|at| at.elapsed() < cooldown) {
                finger.answer(id, false);
                return;
            }
            let matched = auth.authenticate(REASON, &|| !finger.waiting(id));
            *last = (!matched).then(Instant::now);
            finger.answer(id, matched);
        });
    })
}

/// The Mac's `LAContext`, spoken to with the Objective-C runtime alone, as the camera is.
pub struct LocalAuth;

const FRAMEWORK: &str = "/System/Library/Frameworks/LocalAuthentication.framework/LocalAuthentication";
/// `LAPolicyDeviceOwnerAuthenticationWithBiometrics`: Touch ID, and not the password.
const BIOMETRICS_ONLY: isize = 1;

fn context() -> Option<Retained<AnyObject>> {
    let path = CString::new(FRAMEWORK).ok()?;
    // SAFETY: a plain dlopen of a system framework; the handle is kept open for the life of the process.
    let handle = unsafe { libc::dlopen(path.as_ptr() as *const c_char, libc::RTLD_LAZY) };
    if handle.is_null() {
        return None;
    }
    let class = AnyClass::get(c"LAContext")?;
    // SAFETY: `new` is NSObject's; LAContext is a plain class.
    unsafe { msg_send![class, new] }
}

fn string(text: &str) -> Option<Retained<AnyObject>> {
    let text = CString::new(text).ok()?;
    let class = AnyClass::get(c"NSString")?;
    // SAFETY: a UTF-8 string that outlives the call, which copies it.
    unsafe { msg_send![class, stringWithUTF8String: text.as_ptr()] }
}

impl LocalAuth {
    /// Whether this Mac can ask for Touch ID right now (it has the sensor, a finger is enrolled, it is not locked out).
    /// Nothing is shown and nobody is asked.
    pub fn available() -> bool {
        let Some(ctx) = context() else { return false };
        // SAFETY: `canEvaluatePolicy:error:` takes a policy and an optional error out-parameter.
        let ok: Bool = unsafe {
            msg_send![&*ctx, canEvaluatePolicy: BIOMETRICS_ONLY, error: std::ptr::null_mut::<*mut AnyObject>()]
        };
        ok.as_bool()
    }
}

impl Authenticator for LocalAuth {
    fn authenticate(&self, reason: &str, abandoned: &dyn Fn() -> bool) -> bool {
        let (Some(ctx), Some(reason)) = (context(), string(reason)) else { return false };
        // No "Enter Password" button: the policy takes biometrics only, and the button would only end the prompt.
        if let Some(empty) = string("") {
            // SAFETY: a property of LAContext, set to a string.
            unsafe {
                let _: () = msg_send![&*ctx, setLocalizedFallbackTitle: &*empty];
            }
        }
        // SAFETY: as above.
        let can: Bool = unsafe {
            msg_send![&*ctx, canEvaluatePolicy: BIOMETRICS_ONLY, error: std::ptr::null_mut::<*mut AnyObject>()]
        };
        if !can.as_bool() {
            eprintln!("notvm: Touch ID is not available on this Mac (no sensor, no finger enrolled, or locked out)");
            return false;
        }
        let (tx, rx) = channel::<bool>();
        let tx = Mutex::new(tx);
        let reply = RcBlock::new(move |success: Bool, _error: *mut AnyObject| {
            let _ = tx.lock().unwrap().send(success.as_bool());
        });
        // SAFETY: the context and the block live until the reply has come or the context has been invalidated.
        unsafe {
            let _: () = msg_send![&*ctx, evaluatePolicy: BIOMETRICS_ONLY, localizedReason: &*reason, reply: &*reply];
        }
        let end = Instant::now() + PROMPT_LIFE;
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(matched) => return matched,
                Err(RecvTimeoutError::Disconnected) => return false,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if abandoned() || Instant::now() >= end {
                // SAFETY: `invalidate` ends a prompt that is up; its reply then comes with an error.
                unsafe {
                    let _: () = msg_send![&*ctx, invalidate];
                }
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb_fingerprint::UsbFingerprint;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Says what it was told to, after `delay`, and notes how it was asked.
    struct Fake {
        says: bool,
        delay: Duration,
        asked: AtomicUsize,
        reasons: Mutex<Vec<String>>,
        saw_abandoned: Mutex<bool>,
    }

    impl Fake {
        fn new(says: bool, delay: Duration) -> Arc<Fake> {
            Arc::new(Fake {
                says,
                delay,
                asked: AtomicUsize::new(0),
                reasons: Mutex::new(vec![]),
                saw_abandoned: Mutex::new(false),
            })
        }
    }

    impl Authenticator for Fake {
        fn authenticate(&self, reason: &str, abandoned: &dyn Fn() -> bool) -> bool {
            self.asked.fetch_add(1, Ordering::SeqCst);
            self.reasons.lock().unwrap().push(reason.to_string());
            let end = Instant::now() + self.delay;
            while Instant::now() < end {
                if abandoned() {
                    *self.saw_abandoned.lock().unwrap() = true;
                    return false;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            self.says
        }
    }

    fn wait_for(what: impl Fn() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if what() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    /// A reader whose capture command has been sent, with the prompt in place; the finger's wait has the id 1.
    fn waiting(auth: Arc<dyn Authenticator>, cooldown: Duration) -> (UsbFingerprint, Finger) {
        use crate::xhci::host::HostDevice;
        let dev = UsbFingerprint::new(1, None);
        let finger = dev.finger();
        finger.set_prompt(prompt(auth, cooldown));
        let mut capture = crate::usb_fingerprint::capture_command_for_tests(1);
        dev.transfer(0x01, false, &mut capture, &|| false);
        (dev, finger)
    }

    #[test]
    fn the_person_is_asked_with_the_reason_and_a_touch_is_a_match() {
        let fake = Fake::new(true, Duration::ZERO);
        let (dev, finger) = waiting(fake.clone(), COOLDOWN);
        assert!(wait_for(|| fake.asked.load(Ordering::SeqCst) == 1));
        assert_eq!(*fake.reasons.lock().unwrap(), ["Unlock this machine's fingerprint reader"]);
        assert!(wait_for(|| crate::usb_fingerprint::finger_arrived_for_tests(&dev) == Some(true)));
        drop(finger);
    }

    #[test]
    fn a_refused_or_cancelled_prompt_is_no_match() {
        let fake = Fake::new(false, Duration::ZERO);
        let (dev, _finger) = waiting(fake.clone(), COOLDOWN);
        assert!(wait_for(|| crate::usb_fingerprint::finger_arrived_for_tests(&dev) == Some(false)));
    }

    #[test]
    fn a_prompt_nobody_waits_for_any_more_is_taken_down() {
        let fake = Fake::new(true, Duration::from_secs(30));
        let (dev, finger) = waiting(fake.clone(), COOLDOWN);
        assert!(wait_for(|| fake.asked.load(Ordering::SeqCst) == 1));
        // `ctl finger` answers first; the prompt is told it is not wanted and its answer is refused.
        finger.touch(true, Duration::from_secs(1)).unwrap();
        assert!(wait_for(|| *fake.saw_abandoned.lock().unwrap()));
        // Its own answer, when it comes, is not taken in place of the one that was.
        assert_eq!(crate::usb_fingerprint::finger_arrived_for_tests(&dev), Some(true));
    }

    #[test]
    fn a_guest_that_asks_again_straight_after_a_refusal_is_not_given_another_prompt() {
        use crate::xhci::host::HostDevice;
        let fake = Fake::new(false, Duration::ZERO);
        let (dev, _finger) = waiting(fake.clone(), Duration::from_secs(60));
        assert!(wait_for(|| crate::usb_fingerprint::finger_arrived_for_tests(&dev) == Some(false)));
        // The guest asks again (a new command first drops what was waited for).
        let mut again = crate::usb_fingerprint::capture_command_for_tests(2);
        dev.transfer(0x01, false, &mut again, &|| false);
        assert!(wait_for(|| crate::usb_fingerprint::finger_arrived_for_tests(&dev) == Some(false)));
        assert_eq!(fake.asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_mac_can_say_whether_touch_id_is_there_without_showing_anything() {
        // Only that it answers: whether this Mac has the sensor is not for the test to know.
        let _ = LocalAuth::available();
    }
}
