//! A USB stick made of files from the Mac, for a guest with nothing installed to take them otherwise: from files
//! dropped on the window without `--helper`, and `notvm ctl <disk> usb-stick`. The image is made in the temporary
//! folder (the sandbox's own, for a sandboxed machine), plugged in, and taken away when the stick is pulled out or the
//! machine ends. One left by a machine that was killed is taken away by the next that makes a stick.

use notvm_devices::usb_stick::{self, Contents, Format, Limits};
use notvm_devices::xhci::host::Speed;
use notvm_devices::xhci::XhciInput;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Once};

const PREFIX: &str = "notvm-usb-stick-";

/// The room kept free on the Mac besides the stick.
const KEEP_FREE: u64 = 1 << 30;

/// The images made, and plugged in or about to be.
static MADE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static NEXT: AtomicU32 = AtomicU32::new(1);
static AT_EXIT: Once = Once::new();

extern "C" fn take_all_away() {
    // Not waited for: a thread that holds it is cut off by the exit anyway.
    if let Ok(made) = MADE.try_lock() {
        made.iter().for_each(|path| drop(std::fs::remove_file(path)));
    }
}

/// What is to go on a stick, gathered and checked, before the slow part.
pub struct Planned {
    contents: Contents,
    format: Format,
    writable: bool,
}

impl Planned {
    /// What the stick is, for the user.
    pub fn describe(&self) -> String {
        let what = match self.contents.entries {
            1 => "1 file or folder".to_string(),
            n => format!("{n} files and folders"),
        };
        let left = match self.contents.left_out.len() {
            0 => String::new(),
            n => format!("; {n} links and the like left out"),
        };
        let mode = if self.writable { "writable, changes are thrown away" } else { "read-only" };
        format!(
            "a {} USB stick of {what}, {} MiB, {mode}{left}",
            self.format.name(),
            self.contents.bytes.div_ceil(1 << 20)
        )
    }
}

/// Gather `paths` for a stick, and refuse what cannot be made.
pub fn plan(paths: &[PathBuf], writable: bool) -> Result<Planned, String> {
    let contents = usb_stick::gather(paths, Limits::default())?;
    let format = contents.format();
    let free = free_bytes(&std::env::temp_dir()).unwrap_or(u64::MAX);
    if contents.bytes.saturating_add(KEEP_FREE) > free {
        return Err(format!(
            "the Mac has {} MiB free where the stick is made, too little for {} MiB",
            free >> 20,
            contents.bytes >> 20
        ));
    }
    Ok(Planned { contents, format, writable })
}

/// Make the stick's image and plug it in. The image is taken away again if it cannot be plugged in.
pub fn make(usb: &XhciInput, planned: &Planned) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    // Asked before the copying, which can take long; a stick is a high-speed device.
    if !usb.has_free_port(Speed::High) {
        return Err("no USB port is free".into());
    }
    let folder = std::env::temp_dir();
    sweep(&folder);
    AT_EXIT.call_once(|| {
        // SAFETY: a function that takes nothing and returns nothing, as `atexit` wants.
        unsafe { libc::atexit(take_all_away) };
    });
    let image = folder.join(format!("{PREFIX}{}-{}.img", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    MADE.lock().unwrap().push(image.clone());
    let made = (|| {
        // A writable stick has room for what the guest writes, which is lost with it.
        let spare = if planned.writable { (planned.contents.bytes / 10).max(64 << 20) } else { 0 };
        usb_stick::write(&planned.contents, &image, planned.format, "NOTVM", spare)
            .map_err(|e| format!("cannot make the stick: {e}"))?;
        // A drive is read-only when its image cannot be written.
        if !planned.writable {
            std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o400)).map_err(|e| e.to_string())?;
        }
        let drive = notvm_devices::usb_disk::UsbDisk::open(&image).map_err(|e| e.to_string())?;
        usb.plug(Arc::new(drive))
    })();
    if made.is_err() {
        forget(&image);
    }
    made
}

/// Make the stick in the background, as a window cannot wait for it; what goes wrong is said on the terminal.
pub fn make_later(usb: XhciInput, planned: Planned) {
    std::thread::spawn(move || {
        if let Err(e) = make(&usb, &planned) {
            eprintln!("notvm: {e}");
        }
    });
}

/// Whether `path` is the image of a stick made here.
fn is_made(path: &Path) -> bool {
    MADE.lock().unwrap().iter().any(|made| made == path)
}

/// Take the image of a stick away, once it is pulled out.
pub fn forget(path: &Path) {
    let mut made = MADE.lock().unwrap();
    if let Some(at) = made.iter().position(|p| p == path) {
        let _ = std::fs::remove_file(made.remove(at));
    }
}

/// Pull out every stick made here, and take their images away.
pub fn eject_all(usb: &XhciInput) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let made: Vec<PathBuf> = MADE.lock().unwrap().clone();
    if made.is_empty() {
        return Err("no USB stick was made for this machine".into());
    }
    for path in made {
        if let Ok(file) = std::fs::metadata(&path) {
            // One the guest's own eject left in place is pulled out now; one already out is only taken away.
            let _ = usb.unplug(file.dev(), file.ino());
        }
        forget(&path);
    }
    Ok(())
}

/// Detach a drive, and take its image away if it was a stick made here.
pub fn detached(path: &Path) {
    if is_made(path) {
        forget(path);
    }
}

/// Take away the images that machines no longer running left behind.
fn sweep(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = owner(&name.to_string_lossy()) else { continue };
        // SAFETY: signal 0 only asks whether the process is there.
        let gone =
            unsafe { libc::kill(pid, 0) } == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if gone {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The process that made the stick image of this name.
fn owner(name: &str) -> Option<i32> {
    let rest = name.strip_prefix(PREFIX)?.strip_suffix(".img")?;
    let (pid, n) = rest.split_once('-')?;
    n.parse::<u32>().ok()?;
    pid.parse().ok().filter(|&pid| pid > 0)
}

fn free_bytes(folder: &Path) -> Option<u64> {
    let path = std::ffi::CString::new(folder.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: a zeroed statvfs is valid, and the call fills it in from a null-terminated path.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(path.as_ptr(), &mut stat) } == 0).then(|| stat.f_bavail as u64 * stat.f_frsize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_left_image_is_known_by_its_name() {
        assert_eq!(owner("notvm-usb-stick-123-4.img"), Some(123));
        assert_eq!(owner("notvm-usb-stick-123.img"), None);
        assert_eq!(owner("notvm-usb-stick-x-1.img"), None);
        assert_eq!(owner("notvm-usb-stick-0-1.img"), None);
        assert_eq!(owner("other-123-4.img"), None);
    }

    #[test]
    fn a_stick_is_made_and_plugged_in_and_taken_away_when_pulled_out() {
        use std::os::unix::fs::MetadataExt;
        let ram = Arc::new(notvm_core::mem::GuestRam::new(0x4000_0000, 1 << 16));
        let (_xhci, usb) = notvm_devices::xhci::Xhci::with_irq(ram, Box::new(|_| {}));
        let dir = std::env::temp_dir().join(format!("notvm-stick-cli-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hello.txt"), b"hello").unwrap();
        let planned = plan(&[dir.join("hello.txt")], false).unwrap();
        assert!(planned.describe().starts_with("a FAT32 USB stick of 1 file or folder, 1 MiB, read-only"));
        make(&usb, &planned).unwrap();
        let image = MADE.lock().unwrap().last().unwrap().clone();
        assert!(image.exists());
        let file = std::fs::metadata(&image).unwrap();
        assert!(usb.is_attached(file.dev(), file.ino()));
        assert!(!usb.writable_drives(), "a stick is read-only unless asked");
        eject_all(&usb).unwrap();
        assert!(!image.exists());
        assert!(eject_all(&usb).is_err());

        // With every port taken it is said at once: nothing is copied, so a file gone meanwhile is not missed.
        while usb.has_free_port(Speed::High) {
            make(&usb, &planned).unwrap();
        }
        std::fs::remove_file(dir.join("hello.txt")).unwrap();
        assert_eq!(make(&usb, &planned).unwrap_err(), "no USB port is free");
        eject_all(&usb).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
