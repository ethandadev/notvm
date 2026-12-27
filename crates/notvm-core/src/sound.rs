//! What the guest plays, for one listener in the process at a time: a recording of the screen with its sound. The
//! sound card says it is there ([`card_present`]) and hands over each piece of what it plays ([`heard`]), in its own
//! format, at the moment it is taken from the guest.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;

/// Takes 16-bit little-endian samples, interleaved, with the rate and the number of channels.
pub type Listener = Box<dyn FnMut(&[u8], u32, u32) + Send>;

static LISTENER: Mutex<Option<Listener>> = Mutex::new(None);
static LISTENING: AtomicBool = AtomicBool::new(false);
static CARD: AtomicBool = AtomicBool::new(false);
static MUTED: AtomicBool = AtomicBool::new(false);
static FAN: AtomicBool = AtomicBool::new(false);
static VOLUME: AtomicU8 = AtomicU8::new(FULL);
static KEPT: Mutex<Option<File>> = Mutex::new(None);

/// The volume of a machine nobody has turned down, in percent.
pub const FULL: u8 = 100;

/// Silence the Mac, or let it be heard again. The guest is not told, and a listener keeps the sound. One machine to a
/// process, so one flag.
pub fn set_muted(muted: bool) {
    MUTED.store(muted, Ordering::Relaxed);
}

pub fn muted() -> bool {
    MUTED.load(Ordering::Relaxed)
}

/// How loud the machine is to be on the Mac, in percent of [`FULL`]; more counts as that. The guest is not told, a
/// listener keeps the sound at its full level, and the Mac's own volume is not touched.
pub fn set_volume(percent: u8) {
    let percent = percent.min(FULL);
    VOLUME.store(percent, Ordering::Relaxed);
    if let Some(file) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        // Only for the process after a reset, which without it starts at full volume.
        let _ = file.write_all_at(&[percent], 0);
    }
}

pub fn volume() -> u8 {
    VOLUME.load(Ordering::Relaxed)
}

/// Keep the volume in `file`, which outlives this process, and take up what an earlier one left there.
pub fn keep_volume_in(file: File) {
    let mut left = [0];
    if file.read_at(&mut left, 0).is_ok_and(|read| read == 1) {
        VOLUME.store(left[0].min(FULL), Ordering::Relaxed);
    }
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
}

/// What to multiply each sample by for a volume. Squared, as the ear hears loudness: half is -12 dB.
pub fn gain_of(percent: u8) -> f32 {
    let part = f32::from(percent.min(FULL)) / f32::from(FULL);
    part * part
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_volume_is_left_for_the_next_process_and_full_is_unchanged() {
        assert_eq!((gain_of(0), gain_of(100), gain_of(200), gain_of(50)), (0.0, 1.0, 1.0, 0.25));
        let path = std::env::temp_dir().join(format!("notvm-volume-test-{}", std::process::id()));
        let open = || File::options().read(true).write(true).create(true).truncate(false).open(&path).unwrap();
        keep_volume_in(open());
        assert_eq!(volume(), FULL);
        set_volume(30);
        VOLUME.store(FULL, Ordering::Relaxed);
        keep_volume_in(open());
        assert_eq!(volume(), 30);
        set_volume(250);
        assert_eq!(volume(), FULL);
        *KEPT.lock().unwrap() = None;
        std::fs::remove_file(&path).unwrap();
    }
}
