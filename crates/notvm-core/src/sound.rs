//! What the guest plays, for one listener in the process at a time: a recording of the screen with its sound. The
//! sound card says it is there ([`card_present`]) and hands over each piece of what it plays ([`heard`]), in its own
//! format, at the moment it is taken from the guest.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Takes 16-bit little-endian samples, interleaved, with the rate and the number of channels.
pub type Listener = Box<dyn FnMut(&[u8], u32, u32) + Send>;

static LISTENER: Mutex<Option<Listener>> = Mutex::new(None);
static LISTENING: AtomicBool = AtomicBool::new(false);
static CARD: AtomicBool = AtomicBool::new(false);
static MUTED: AtomicBool = AtomicBool::new(false);
static FAN: AtomicBool = AtomicBool::new(false);

/// Silence the Mac, or let it be heard again. The guest is not told, and a listener keeps the sound. One machine to a
/// process, so one flag.
pub fn set_muted(muted: bool) {
    MUTED.store(muted, Ordering::Relaxed);
}

pub fn muted() -> bool {
    MUTED.load(Ordering::Relaxed)
}

/// The machine has a sound card.
pub fn card_present() {
    CARD.store(true, Ordering::SeqCst);
}

pub fn has_card() -> bool {
    CARD.load(Ordering::SeqCst)
}

/// The machine plays its fan's noise on the Mac, sound card or not.
pub fn fan_present() {
    FAN.store(true, Ordering::SeqCst);
}

/// Something of the machine's is heard on the Mac, for [`set_muted`] to silence.
pub fn can_mute() -> bool {
    has_card() || FAN.load(Ordering::SeqCst)
}

/// Hear what the guest plays from now on. False if something listens already.
pub fn listen(listener: Listener) -> bool {
    let mut held = LISTENER.lock().unwrap_or_else(|e| e.into_inner());
    if held.is_some() {
        return false;
    }
    *held = Some(listener);
    LISTENING.store(true, Ordering::SeqCst);
    true
}

/// Stop hearing it.
pub fn stop_listening() {
    LISTENING.store(false, Ordering::SeqCst);
    *LISTENER.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The card has taken these samples from the guest to be played.
pub fn heard(samples: &[u8], rate: u32, channels: u32) {
    if !LISTENING.load(Ordering::Relaxed) {
        return;
    }
    if let Some(listener) = LISTENER.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        listener(samples, rate, channels);
    }
}
