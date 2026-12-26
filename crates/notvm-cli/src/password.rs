//! Where the password of an encrypted disk comes from: the terminal, standard input, or the Keychain. Never an
//! argument or an environment variable, which other programs can read.
use notvm_devices::crypto::{wipe, Secret};
use std::ffi::{c_char, c_void, CStr};
use std::io;

/// The Keychain's service name for disk passwords.
const SERVICE: &str = "notvm disk";
/// The fewest characters of a new password.
const FEWEST: usize = 8;
/// The longest password that is read.
const LONGEST: usize = 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum From {
    #[default]
    Terminal,
    /// A line of standard input for each password.
    Stdin,
    /// The Keychain item with this account, for a disk's existing password.
    Keychain(String),
    /// What a test would type.
    #[cfg(test)]
    Given(Vec<u8>),
}

extern "C" {
    fn readpassphrase(prompt: *const c_char, buf: *mut c_char, size: usize, flags: i32) -> *mut c_char;
}

/// Fail if there is no terminal, rather than read the password from standard input with it shown.
const RPP_REQUIRE_TTY: i32 = 2;

#[link(name = "Security", kind = "framework")]
extern "C" {
    fn SecKeychainFindGenericPassword(
        keychain: *const c_void,
        service_length: u32,
        service: *const u8,
        account_length: u32,
        account: *const u8,
        password_length: *mut u32,
        password: *mut *mut c_void,
        item: *mut *const c_void,
    ) -> i32;
    fn SecKeychainItemFreeContent(attributes: *const c_void, data: *mut c_void) -> i32;
}

fn terminal(prompt: &CStr) -> io::Result<Secret> {
    let mut buf = vec![0u8; LONGEST + 1];
    // SAFETY: a terminated prompt, and a buffer with its size.
    let got = unsafe { readpassphrase(prompt.as_ptr(), buf.as_mut_ptr().cast(), buf.len(), RPP_REQUIRE_TTY) };
    let done = if got.is_null() {
        Err(io::Error::other(
            "there is no terminal to ask for the password on; use --password-stdin or --password-keychain",
        ))
    } else {
        let length = buf.iter().position(|&b| b == 0).unwrap_or(0);
        Ok(Secret::new(buf[..length].to_vec()))
    };
    wipe(&mut buf);
    done
}

/// One line of the descriptor `fd`, without its end. Read a byte at a time: what follows is someone else's, as the
/// machine's console is.
fn line(fd: i32) -> io::Result<Secret> {
    let mut buf = vec![0u8; LONGEST];
    let mut length = 0;
    let done = loop {
        let mut byte = 0u8;
        // SAFETY: room for the one byte asked for.
        match unsafe { libc::read(fd, (&mut byte as *mut u8).cast(), 1) } {
            1 if byte == b'\n' => break Ok(()),
            1 if length == LONGEST => break Err(io::Error::other("the password is too long")),
            1 => {
                buf[length] = byte;
                length += 1;
            }
            0 if length > 0 => break Ok(()),
            0 => break Err(io::Error::other("no password came on standard input")),
            _ => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    break Err(e);
                }
            }
        }
    };
    let end = if buf[..length].ends_with(b"\r") { length - 1 } else { length };
    let password = done.map(|()| Secret::new(buf[..end].to_vec()));
    wipe(&mut buf);
    password
}

fn keychain(account: &str) -> io::Result<Secret> {
    let mut length = 0u32;
    let mut data = std::ptr::null_mut();
    // SAFETY: each name goes with its length; the system sets `length` and `data` when it returns success.
    let status = unsafe {
        SecKeychainFindGenericPassword(
            std::ptr::null(),
            SERVICE.len() as u32,
            SERVICE.as_ptr(),
            account.len() as u32,
            account.as_ptr(),
            &mut length,
            &mut data,
            std::ptr::null_mut(),
        )
    };
    if status != 0 || data.is_null() {
        return Err(io::Error::other(format!(
            "the Keychain gave no password for service \"{SERVICE}\" and account \"{account}\" (error {status})"
        )));
    }
    // SAFETY: what the call returned, copied before it is given back.
    let password = Secret::new(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length as usize) }.to_vec());
    // SAFETY: the data came from the call above and is freed once.
    unsafe { SecKeychainItemFreeContent(std::ptr::null(), data) };
    Ok(password)
}

impl From {
    /// The password of a disk that is there.
    pub fn existing(&self) -> io::Result<Secret> {
        self.ask(c"Password of the disk: ")
    }

    /// The password of the second disk: another line, or the same Keychain item as the first.
    pub fn existing_second(&self) -> io::Result<Secret> {
        self.ask(c"Password of the second disk: ")
    }

    fn ask(&self, prompt: &CStr) -> io::Result<Secret> {
        match self {
            From::Terminal => terminal(prompt),
            From::Stdin => line(0),
            From::Keychain(account) => keychain(account),
            #[cfg(test)]
            From::Given(password) => Ok(Secret::new(password.clone())),
        }
    }

    /// A password that a disk is to have from now on. Typed twice on a terminal. The Keychain names the password of a
    /// disk that is there, so with it a new one is asked for on the terminal.
    pub fn new_password(&self) -> io::Result<Secret> {
        let password = match self {
            #[cfg(test)]
            From::Given(password) => Secret::new(password.clone()),
            From::Stdin => line(0)?,
            From::Terminal | From::Keychain(_) => {
                let first = terminal(c"New password: ")?;
                let second = terminal(c"The same again: ")?;
                if *first != *second {
                    return Err(io::Error::other("the two passwords differ"));
                }
                first
            }
        };
        long_enough(&password)?;
        Ok(password)
    }
}

fn long_enough(password: &[u8]) -> io::Result<()> {
    let characters = std::str::from_utf8(password).map_or(password.len(), |text| text.chars().count());
    match characters {
        FEWEST.. => Ok(()),
        _ => Err(io::Error::other(format!("a new password has at least {FEWEST} characters"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;

    #[test]
    fn one_line_is_taken_and_the_rest_is_left() {
        let (mut reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(b"first one\r\nsecond\ntyped into the console").unwrap();
        drop(writer);
        assert_eq!(&*line(reader.as_raw_fd()).unwrap(), b"first one");
        assert_eq!(&*line(reader.as_raw_fd()).unwrap(), b"second");
        let mut rest = String::new();
        reader.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "typed into the console");
        assert!(line(reader.as_raw_fd()).is_err(), "no password is not an empty one");
    }

    #[test]
    fn a_new_password_is_not_a_short_one() {
        assert!(long_enough(b"1234567").is_err());
        assert!(long_enough("éééé".as_bytes()).is_err(), "counted in characters");
        long_enough(b"12345678").unwrap();
    }
}
