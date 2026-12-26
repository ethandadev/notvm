//! Saying that the 3D renderer crashed. OpenGL is drawn in this process, by a library that runs what the guest sends
//! on a driver that is not ours, so a fault there ends the machine; Vulkan is drawn in a process of its own, whose end
//! the machine survives without it. Either way a line on the machine's console says so, by which the app counts: after
//! two it starts the machine without 3D.
//!
//! Nothing is mended here. The signal goes on to whoever had it before, and the Mac writes its crash report.
use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What the console says. Not a "notvm:" line, which the app takes for the reason the machine stopped. The app looks for
/// this very line (`Library.rendererCrashed`).
pub const NOTICE: &str = "[notvm] the 3D renderer crashed";

/// What a fault in a library ends with: `SIGTRAP` is how Apple's libraries stop at what they do not expect.
const SIGNALS: [libc::c_int; 6] =
    [libc::SIGSEGV, libc::SIGBUS, libc::SIGABRT, libc::SIGILL, libc::SIGTRAP, libc::SIGFPE];

/// The thread the renderer runs on (`pthread_self`), or 0.
static RENDERER: AtomicUsize = AtomicUsize::new(0);

/// Who had each signal before. Written before the handler that reads it is in place, by the one thread there is.
struct Before(UnsafeCell<[MaybeUninit<libc::sigaction>; SIGNALS.len()]>);
// SAFETY: see above.
unsafe impl Sync for Before {}
static BEFORE: Before = Before(UnsafeCell::new([const { MaybeUninit::uninit() }; SIGNALS.len()]));

/// Say so if this thread crashes, on which the renderer is about to start. Once in a process.
pub fn watch_this_thread() {
    // SAFETY: the actions are initialised, `BEFORE` is written before the signal can come to `crashed`, and the handler
    // calls only what may be called in one.
    unsafe {
        if RENDERER.swap(libc::pthread_self(), Ordering::SeqCst) != 0 {
            return;
        }
        for (i, &signal) in SIGNALS.iter().enumerate() {
            let before = (*BEFORE.0.get())[i].as_mut_ptr();
            if libc::sigaction(signal, std::ptr::null(), before) != 0 {
                continue;
            }
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = crashed as extern "C" fn(libc::c_int) as usize;
            // On the thread's spare stack, if it has one: the usual one may be what ran out.
            action.sa_flags = libc::SA_ONSTACK;
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

extern "C" fn crashed(signal: libc::c_int) {
    // SAFETY: `write`, `pthread_self` and `sigaction` may be called in a handler; `BEFORE` was written for each signal
    // that comes here.
    unsafe {
        if libc::pthread_self() == RENDERER.load(Ordering::SeqCst) {
            let line = line_of_its_own();
            libc::write(libc::STDERR_FILENO, line.as_ptr().cast(), line.len());
        }
        if let Some(i) = SIGNALS.iter().position(|&s| s == signal) {
            // Going back does what faulted again, or lets `abort` raise it again, and then it is theirs.
            libc::sigaction(signal, (*BEFORE.0.get())[i].as_ptr(), std::ptr::null_mut());
        }
    }
}

/// `NOTICE` on a line of its own, made ahead of time: a handler may not allocate.
const fn line_of_its_own() -> &'static [u8] {
    const LINE: [u8; NOTICE.len() + 2] = {
        let mut line = [b'\n'; NOTICE.len() + 2];
        let mut i = 0;
        while i < NOTICE.len() {
            line[i + 1] = NOTICE.as_bytes()[i];
            i += 1;
        }
        line
    };
    &LINE
}

/// Say so if the process that draws Vulkan ends in any way but by being told to. It is a child of this one, just
/// started by the library, which does not say which it is.
pub fn watch_server() {
    let Some(server) = child_named(b"virgl_render_server") else { return };
    let _ = std::thread::Builder::new().name("render server".into()).spawn(move || {
        if ended_badly(server) {
            eprintln!("\n{NOTICE}");
        }
    });
}

fn child_named(wanted: &[u8]) -> Option<libc::pid_t> {
    let mut children = [0 as libc::pid_t; 64];
    // SAFETY: the buffers are as long as said.
    unsafe {
        let size = std::mem::size_of_val(&children) as libc::c_int;
        let n = libc::proc_listchildpids(libc::getpid(), children.as_mut_ptr().cast(), size);
        children.iter().take(n.max(0) as usize).copied().find(|&child| {
            let mut name = [0u8; 64];
            let n = libc::proc_name(child, name.as_mut_ptr().cast(), name.len() as u32);
            // The system keeps the first 32 bytes of a name.
            n > 0 && name[..n as usize] == *wanted
        })
    }
}

/// Wait until the child `pid` has ended. The library is the one to collect it, so this only looks.
fn ended_badly(pid: libc::pid_t) -> bool {
    // SAFETY: one event each way, and a queue of our own.
    unsafe {
        let queue = libc::kqueue();
        if queue < 0 {
            return false;
        }
        let mut event: libc::kevent = std::mem::zeroed();
        event.ident = pid as usize;
        event.filter = libc::EVFILT_PROC;
        event.flags = libc::EV_ADD | libc::EV_ONESHOT;
        event.fflags = libc::NOTE_EXIT | libc::NOTE_EXITSTATUS;
        let change = event;
        let n = loop {
            let n = libc::kevent(queue, &change, 1, &mut event, 1, std::ptr::null());
            if n >= 0 || *libc::__error() != libc::EINTR {
                break n;
            }
        };
        libc::close(queue);
        n == 1 && event.flags & libc::EV_ERROR == 0 && event.data != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Command;

    /// Not a test of its own: what the next one runs in a process that is to crash.
    #[test]
    #[ignore = "crashes"]
    fn crash() {
        let how = std::env::var("NOTVM_TEST_CRASH").unwrap_or_default();
        std::thread::spawn(move || {
            watch_this_thread();
            let wait = std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_millis(50)));
            wait.join().unwrap();
            // SAFETY: none; it is to end the process.
            match how.as_str() {
                "read" => unsafe {
                    std::ptr::read_volatile(std::ptr::without_provenance::<u32>(0x40));
                },
                "abort" => unsafe { libc::abort() },
                "elsewhere" => std::thread::spawn(|| unsafe { libc::abort() }).join().unwrap(),
                _ => {}
            }
        })
        .join()
        .unwrap();
    }

    fn crashed_by(how: &str) -> (Option<i32>, bool) {
        let ended = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "renderer_crash::tests::crash", "--ignored", "--nocapture"])
            .env("NOTVM_TEST_CRASH", how)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&ended.stderr).into_owned();
        (ended.status.signal(), said.lines().any(|line| line == NOTICE))
    }

    #[test]
    fn a_crash_of_the_renderers_thread_is_said_and_still_ends_the_process() {
        assert_eq!(crashed_by("read"), (Some(libc::SIGSEGV), true));
        assert_eq!(crashed_by("abort"), (Some(libc::SIGABRT), true));
        assert_eq!(crashed_by("elsewhere"), (Some(libc::SIGABRT), false), "not the renderer's");
        assert_eq!(crashed_by(""), (None, false));
    }

    #[test]
    fn a_child_that_ends_badly_is_told_from_one_that_does_not() {
        let run = |script: &str| Command::new("/bin/sh").args(["-c", script]).spawn().unwrap();
        for (script, badly) in [("sleep 0.2", false), ("sleep 0.2; kill -SEGV $$", true), ("sleep 0.2; exit 3", true)] {
            let mut child = run(script);
            assert_eq!(ended_badly(child.id() as libc::pid_t), badly, "{script}");
            child.wait().unwrap();
        }
        let mut child = Command::new("/bin/sleep").arg("5").spawn().unwrap();
        let found = (0..100).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            child_named(b"sleep")
        });
        assert!(found.is_some());
        assert_eq!(child_named(b"virgl_render_server"), None);
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
