//! A serial device of the Mac's (`/dev/cu.*`, a USB adapter's for one) joined to the guest's console: what the guest
//! prints goes out on the line, and what comes in on it is typed into the guest. Eight data bits, no parity, one stop
//! bit, no flow control.
use std::fs::File;
use std::io::{self, Error, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::mpsc::{sync_channel, SyncSender};

/// How much of the guest's output may wait for a slow line before more is dropped, in pieces.
const WAITING: usize = 256;

fn check(result: libc::c_int) -> io::Result<()> {
    if result < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Open the serial device at `path` and set it to `baud`, with nothing done to the bytes.
pub fn open(path: &Path, baud: u32) -> io::Result<File> {
    // Without O_NONBLOCK, opening a line waits until something raises its carrier.
    let line = File::options().read(true).write(true).custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK).open(path)?;
    let fd = line.as_raw_fd();
    // SAFETY: each call takes a descriptor that is open, and a structure of its own type that is filled before it is
    // read.
    unsafe {
        if libc::isatty(fd) != 1 {
            return Err(Error::other("not a serial device"));
        }
        let mut settings: libc::termios = std::mem::zeroed();
        check(libc::tcgetattr(fd, &raw mut settings))?;
        libc::cfmakeraw(&raw mut settings);
        settings.c_cflag &= !(libc::CSTOPB | libc::PARENB | libc::CRTSCTS);
        settings.c_cflag |= libc::CLOCAL | libc::CREAD;
        // A read waits for at least one byte.
        settings.c_cc[libc::VMIN] = 1;
        settings.c_cc[libc::VTIME] = 0;
        check(libc::cfsetspeed(&raw mut settings, libc::speed_t::from(baud)))?;
        check(libc::tcsetattr(fd, libc::TCSANOW, &raw const settings))
            .map_err(|e| Error::new(e.kind(), format!("cannot set {baud} baud: {e}")))?;
        // No one else opens it meanwhile.
        check(libc::ioctl(fd, libc::TIOCEXCL as libc::c_ulong))?;
        // From here on reads and writes wait, each on a thread of its own.
        let flags = libc::fcntl(fd, libc::F_GETFL);
        check(flags)?;
        check(libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK))?;
    }
    Ok(line)
}

/// Carry bytes both ways: what arrives goes to `input`, and what is sent on the channel returned goes out. The sender
/// should not wait: what does not fit is for it to drop.
pub fn connect(line: File, mut input: impl FnMut(&[u8]) + Send + 'static) -> io::Result<SyncSender<Vec<u8>>> {
    let mut reading = line.try_clone()?;
    std::thread::Builder::new().name("serial-in".into()).spawn(move || {
        let mut buf = [0u8; 256];
        loop {
            match reading.read(&mut buf) {
                Ok(n @ 1..) => input(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                // Unplugged, or the other end closed.
                _ => return eprintln!("notvm: the serial device is gone; nothing more is read from it"),
            }
        }
    })?;
    let (output, printed) = sync_channel::<Vec<u8>>(WAITING);
    let mut writing = line;
    std::thread::Builder::new().name("serial-out".into()).spawn(move || {
        for bytes in printed {
            if writing.write_all(&bytes).is_err() {
                return;
            }
        }
    })?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pl011::Pl011;
    use notvm_core::bus::Device;
    use std::os::fd::FromRawFd;
    use std::sync::mpsc::channel;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// A pseudo-terminal: the end that stands for the other side of the line, and the path of the line itself.
    fn pty() -> (File, std::path::PathBuf) {
        // SAFETY: the calls are given a descriptor they made, and the name is copied before another call can change
        // it.
        unsafe {
            let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            assert!(master >= 0);
            assert_eq!(libc::grantpt(master), 0);
            assert_eq!(libc::unlockpt(master), 0);
            let name = std::ffi::CStr::from_ptr(libc::ptsname(master)).to_str().unwrap().to_string();
            (File::from_raw_fd(master), name.into())
        }
    }

    #[test]
    fn the_console_is_carried_over_a_serial_line_both_ways() {
        let (mut far, path) = pty();
        let line = open(&path, 9600).unwrap();
        // SAFETY: reads the settings of an open descriptor.
        let speed = unsafe {
            let mut settings: libc::termios = std::mem::zeroed();
            assert_eq!(libc::tcgetattr(line.as_raw_fd(), &raw mut settings), 0);
            assert_eq!(settings.c_lflag & (libc::ECHO | libc::ICANON), 0);
            libc::cfgetospeed(&settings)
        };
        assert_eq!(speed, 9600);
        let uart = Arc::new(Mutex::new(Pl011::new(33)));
        let typed = uart.clone();
        let (seen, arrived) = channel();
        let output = connect(line, move |bytes| {
            bytes.iter().for_each(|&b| typed.lock().unwrap().push_rx(b));
            seen.send(bytes.len()).unwrap();
        })
        .unwrap();
        uart.lock().unwrap().share_line(output);

        // Out: what the guest writes to the data register, byte for byte.
        for &b in b"login: \x1b\x03\n" {
            uart.lock().unwrap().write(0, 1, b.into());
        }
        let mut printed = [0; 10];
        far.read_exact(&mut printed).unwrap();
        assert_eq!(&printed, b"login: \x1b\x03\n");

        // In: what comes down the line is read by the guest, unchanged.
        far.write_all(b"root\r").unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        let mut got = 0;
        while got < 5 {
            got += arrived.recv_timeout(until - Instant::now()).unwrap();
        }
        let read: Vec<u8> = (0..5).map(|_| uart.lock().unwrap().read(0, 1) as u8).collect();
        assert_eq!(read, b"root\r");
    }

    #[test]
    fn what_is_not_a_serial_device_is_turned_down() {
        assert!(open(Path::new("/dev/null"), 9600).is_err());
        assert!(open(Path::new("/no/such/device"), 9600).is_err());
        let file = std::env::temp_dir().join(format!("notvm-serial-{}", std::process::id()));
        std::fs::write(&file, b"notes").unwrap();
        assert!(open(&file, 9600).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"notes");
        std::fs::remove_file(file).unwrap();
    }
}
