//! Guest reboot support.
//!
//! The process the user starts never creates a VM. It runs the VMM as a child process and starts a fresh one when
//! the guest asks for a reset, so RAM, vCPUs, the interrupt controller and devices come up in power-on state.
//! The old VM is always gone, through the ordinary process exit, before the next one is created. (Restarting a
//! process in place while it held a VM coincided with host kernel panics; do not do that.)

use notvm_core::machine::RESET_EXIT_CODE;
use std::process::Command;
use std::time::Duration;

/// Set for the child to the supervisor's process id.
const VMM_ENV: &str = "NOTVM_VMM";

/// In the supervising process, run the VMM children and exit with the last one's status. In a child, return.
pub fn enter() {
    let parent = unsafe { libc::getppid() };
    if std::env::var(VMM_ENV).ok().and_then(|v| v.parse().ok()) == Some(parent) {
        exit_with(parent);
        return;
    }
    let code = supervise(|| {
        let status = std::env::current_exe().and_then(|exe| {
            Command::new(exe).args(std::env::args_os().skip(1)).env(VMM_ENV, std::process::id().to_string()).status()
        });
        match status {
            Ok(s) => s.code().unwrap_or(1),
            Err(e) => {
                eprintln!("notvm: cannot start the VMM process: {e}");
                1
            }
        }
    });
    std::process::exit(code);
}

/// Run `vmm` again for as long as it reports a guest reset.
fn supervise(mut vmm: impl FnMut() -> i32) -> i32 {
    loop {
        let code = vmm();
        if code != RESET_EXIT_CODE {
            return code;
        }
        // Give the kernel a moment to finish releasing the previous VM.
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Make the child exit if the supervisor is killed, so no VM is left running in the background.
fn exit_with(parent: libc::pid_t) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
        if unsafe { libc::getppid() } != parent {
            crate::restore_terminal();
            std::process::exit(1);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restarts_only_on_guest_reset() {
        let mut codes = [RESET_EXIT_CODE, RESET_EXIT_CODE, 0].into_iter();
        assert_eq!(supervise(|| codes.next().unwrap()), 0);
        assert!(codes.next().is_none());
        assert_eq!(supervise(|| 2), 2);
    }
}
