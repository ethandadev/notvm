//! How this run is watched and confined: logs, the serial console, the debugger, the sandbox and the setup screen.

use super::{refuse, Args};
use crate::gdb;

/// Take `k` if it is one of this group's options, reading its value with `val`.
pub(super) fn take(a: &mut Args, k: &str, val: &mut dyn FnMut() -> String) -> bool {
    match k {
        "--timings" => a.timings = true,
        "--verbose" => a.verbose = true,
        "--serial-socket" => a.serial_socket = Some(val()),
        "--serial-device" => a.serial_device = Some(val()),
        "--serial-baud" => {
            a.serial_baud = Some(val().parse().ok().filter(|&b| b != 0).unwrap_or_else(|| refuse(k)));
        }
        "--gdb" => a.gdb = Some(gdb::At::parse(&val()).unwrap_or_else(|| refuse(k))),
        "--gdb-wait" => a.gdb_wait = true,
        "--sandbox" => a.sandbox = Some(true),
        "--no-sandbox" => a.sandbox = Some(false),
        "--setup-screen" => a.setup_screen = Some(true),
        "--no-setup-screen" => a.setup_screen = Some(false),
        _ => return false,
    }
    true
}
