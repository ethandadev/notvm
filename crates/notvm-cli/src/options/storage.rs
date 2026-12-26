//! The disks, and the password of an encrypted one.

use super::Args;
use crate::password;

/// Take `k` if it is one of this group's options, reading its value with `val`.
pub(super) fn take(a: &mut Args, k: &str, val: &mut dyn FnMut() -> String) -> bool {
    match k {
        "--disk" => a.disk = Some(val()),
        "--disposable" => a.disposable = true,
        "--discard-state" => a.discard_state = true,
        "--second-disk" => a.second_disk = Some(val()),
        "--password-stdin" => a.password = password::From::Stdin,
        "--password-keychain" => a.password = password::From::Keychain(val()),
        _ => return false,
    }
    true
}
