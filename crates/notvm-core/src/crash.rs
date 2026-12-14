//! Crash reports: when the VMM panics or a processor stops in a way it cannot go on from, a plain-text report is
//! left in `~/Library/Logs/notvm/<disk name>-<time>.txt`, readable only by its owner, and the process says where on
//! its own console. Nothing is sent anywhere.

use notvm_hv::ffi::*;
use std::cell::Cell;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

/// What a report says of the process it comes from.
struct Context {
    version: String,
    /// The machine's name among the reports: its disk's.
    name: String,
    arguments: Vec<String>,
}

static CONTEXT: OnceLock<Context> = OnceLock::new();

thread_local! {
    /// The processor this thread runs, so that a panic on it can say what the processor held.
    static VCPU: Cell<Option<hv_vcpu_t>> = const { Cell::new(None) };
}

/// The folder reports go in: `~/Library/Logs/notvm`.
pub fn folder() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(Path::new(&home).join("Library/Logs/notvm"))
}

/// What a machine's reports are called after: its disk's name without the extension, or "notvm" without one.
pub fn name_of(disk: Option<&Path>) -> String {
    disk.and_then(Path::file_stem).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "notvm".into())
}

/// Keep what a report needs and write one if the process panics. `version` is notvm's.
pub fn install(version: &str, disk: Option<&Path>, arguments: Vec<String>) {
    let _ = CONTEXT.set(Context { version: version.into(), name: name_of(disk), arguments });
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let place = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        let registers = VCPU.with(Cell::get).map(registers);
        report(&format!("panic: {message}"), place.as_deref(), registers.as_deref());
    }));
}

/// From now on this thread runs the processor `id`.
pub fn running(id: hv_vcpu_t) {
    VCPU.with(|v| v.set(Some(id)));
}

/// A processor stopped with `problem`: write a report with what it holds. Call on the processor's own thread.
pub fn fault(problem: &str, id: hv_vcpu_t) {
    report(problem, None, Some(&registers(id)));
}

/// How the line that says where a report is begins. Not a "notvm:" line, which the app takes for the reason the
/// machine stopped.
pub const NOTICE: &str = "[notvm] a crash report is in ";

/// The line a process prints on its console when it has written the report at `path`. It is the only way a report is
/// tied to its machine: reports of disks with the same name, or names one of which begins another, share a folder.
pub fn notice(path: &Path) -> String {
    format!("{NOTICE}{}", path.display())
}

/// Write a report of `problem` where reports go, and say where. Returns where, if it could be written.
fn report(problem: &str, place: Option<&str>, registers: Option<&str>) -> Option<PathBuf> {
    let context = CONTEXT.get()?;
    let text = compose(context, problem, place, registers, &std::backtrace::Backtrace::force_capture().to_string());
    let path = write(&folder()?, &context.name, &text).ok()?;
    eprintln!("{}", notice(&path));
    Some(path)
}

/// The words of a report.
fn compose(context: &Context, problem: &str, place: Option<&str>, registers: Option<&str>, trace: &str) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "notvm crash report");
    let _ = writeln!(text, "Version: notvm {}", context.version);
    let _ = writeln!(text, "Time: {}", stamp(SystemTime::now(), "%Y-%m-%d %H:%M:%S %z"));
    let _ = writeln!(text, "Process: {}", std::process::id());
    let _ = writeln!(text, "Thread: {}", std::thread::current().name().unwrap_or("(unnamed)"));
    let _ = writeln!(text, "Arguments: {}", context.arguments.join(" "));
    let _ = writeln!(text, "\nProblem: {problem}");
    if let Some(place) = place {
        let _ = writeln!(text, "Where: {place}");
    }
    if let Some(registers) = registers {
        let _ = writeln!(text, "\nProcessor registers:\n{registers}");
    }
    let _ = writeln!(text, "\nBacktrace:\n{trace}");
    let _ = writeln!(text, "This report was only written to this Mac. Nothing was sent anywhere.");
    text
}

/// `when` in local time, by `strftime`'s `format`.
pub fn stamp(when: SystemTime, format: &str) -> String {
    let secs = when.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as libc::time_t;
    let format = std::ffi::CString::new(format).unwrap_or_default();
    let mut buf = [0u8; 64];
    // SAFETY: `parts` is written by localtime_r before strftime reads it; strftime writes at most `buf.len()`.
    let len = unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&secs, &mut parts).is_null() {
            return secs.to_string();
        }
        libc::strftime(buf.as_mut_ptr().cast(), buf.len(), format.as_ptr(), &parts)
    };
    String::from_utf8_lossy(&buf[..len]).into_owned()
}

/// Write `text` as a new report for `name` in `dir`, which is made if it is not there. Only its owner can read it.
pub fn write(dir: &Path, name: &str, text: &str) -> io::Result<PathBuf> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let when = stamp(SystemTime::now(), "%Y-%m-%d-%H%M%S");
    for n in 1.. {
        let file = if n == 1 { format!("{name}-{when}.txt") } else { format!("{name}-{when}-{n}.txt") };
        let path = dir.join(file);
        match std::fs::File::options().write(true).create_new(true).mode(0o600).open(&path) {
            Ok(mut f) => {
                f.write_all(text.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 100 => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

/// What the processor `id` holds. Only its own thread can read it.
fn registers(id: hv_vcpu_t) -> String {
    let reg = |r| {
        let mut v = 0;
        // SAFETY: a processor of this thread's; a failed read leaves zero.
        unsafe { hv_vcpu_get_reg(id, r, &mut v) };
        v
    };
    let sys = |r| {
        let mut v = 0;
        // SAFETY: as above.
        unsafe { hv_vcpu_get_sys_reg(id, r, &mut v) };
        v
    };
    let mut text = String::new();
    for n in 0..31 {
        let _ = write!(text, "x{n:<2} {:#018x}{}", reg(HV_REG_X0 + n), if n % 4 == 3 { "\n" } else { "  " });
    }
    let _ = writeln!(
        text,
        "\npc  {:#018x}  cpsr {:#010x}  sp_el1 {:#018x}",
        reg(HV_REG_PC),
        reg(HV_REG_CPSR),
        sys(HV_SYS_REG_SP_EL1)
    );
    let named = [
        ("ESR_EL1", HV_SYS_REG_ESR_EL1),
        ("FAR_EL1", HV_SYS_REG_FAR_EL1),
        ("ELR_EL1", HV_SYS_REG_ELR_EL1),
        ("SPSR_EL1", HV_SYS_REG_SPSR_EL1),
        ("SCTLR_EL1", HV_SYS_REG_SCTLR_EL1),
        ("TCR_EL1", HV_SYS_REG_TCR_EL1),
        ("TTBR0_EL1", HV_SYS_REG_TTBR0_EL1),
        ("TTBR1_EL1", HV_SYS_REG_TTBR1_EL1),
    ];
    for (name, r) in named {
        let _ = writeln!(text, "{name:<9} {:#018x}", sys(r));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_report_is_private_and_says_where_it_is() {
        let dir = std::env::temp_dir().join(format!("notvm-crash-{}", std::process::id())).join("Logs/notvm");
        let context =
            Context { version: "1.2.3".into(), name: "c".into(), arguments: vec!["--disk".into(), "/x/c.img".into()] };
        let text = compose(&context, "panic: oh no", Some("src/x.rs:1:2"), Some("pc 0x0"), "0: main");
        let first = write(&dir, "c", &text).unwrap();
        let second = write(&dir, "c", "again").unwrap();
        assert_ne!(first, second);
        let name = first.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("c-") && name.ends_with(".txt"), "{name}");
        assert_eq!(std::fs::metadata(&first).unwrap().permissions().mode() & 0o777, 0o600);
        let read = std::fs::read_to_string(&first).unwrap();
        for part in ["notvm 1.2.3", "--disk /x/c.img", "panic: oh no", "Where: src/x.rs:1:2", "pc 0x0", "0: main"] {
            assert!(read.contains(part), "{part} missing from {read}");
        }
        // The console line names this very file, which the supervisor and the app take as it is.
        assert_eq!(notice(&first), format!("[notvm] a crash report is in {}", first.display()));
        assert!(!notice(&first).starts_with("notvm: "));
        std::fs::remove_dir_all(dir.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn reports_are_named_for_the_disk() {
        assert_eq!(name_of(Some(Path::new("/a/b/arch.img"))), "arch");
        assert_eq!(name_of(None), "notvm");
    }
}
