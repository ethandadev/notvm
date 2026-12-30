//! The macOS sandbox around the process that runs the guest, so that a guest that gets out of its machine finds no
//! more of the Mac's files than the machine was given.
//!
//! The profile allows everything but what it names: files are refused except the system's and those granted, and so
//! are the ways of having another program do something unconfined (Apple events, Launch Services, launchd jobs,
//! other programs' Unix sockets, preferences, the keychain's services, Spotlight), the camera and the microphone, starting
//! any program but the few that are named, and making the tokens that widen the sandbox, which a process may otherwise
//! make for itself. A machine with a window or 3D is refused less for now ([`Profile::as_in_1_5`]). See `docs/sandbox.md` for what that leaves
//! open.
//!
//! `sandbox_init` with a profile of one's own is deprecated but what Chromium and others use; there is no supported
//! way for a command-line program to say which paths it may open.

use std::ffi::{c_char, c_int, CStr, CString};
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

extern "C" {
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
    fn sandbox_free_error(error: *mut c_char);
    fn sandbox_extension_issue_file(class: *const c_char, path: *const c_char, flags: u32) -> *mut c_char;
    fn sandbox_extension_consume(token: *const c_char) -> i64;
    fn sandbox_extension_release(handle: i64) -> c_int;
}

/// The classes of the extensions that carry a grant made after the sandbox was put on.
const READ: &CStr = c"com.apple.app-sandbox.read";
const READ_WRITE: &CStr = c"com.apple.app-sandbox.read-write";

/// What the sandboxed process may do beyond the system's own files.
#[derive(Default, Debug)]
pub struct Profile {
    /// (path, whether what is below it goes with it, whether it may be written).
    files: Vec<(PathBuf, bool, bool)>,
    /// Unix sockets, or directories of them, that may be connected or sent to.
    sockets: Vec<PathBuf>,
    pasteboard: bool,
    /// Preference domains beyond [`PREFERENCES`] that may be read.
    domains: Vec<String>,
    /// The programs that may be started, each in this same sandbox.
    programs: Vec<PathBuf>,
    /// Whether nothing is to be reached over the network.
    offline: bool,
    /// Whether what Homebrew and `/usr/local` hold is refused.
    own_libraries: bool,
    camera: bool,
    microphone: bool,
    /// Whether no more is refused than 1.5 refused.
    as_in_1_5: bool,
}

/// The system's own files, which any program reads to run. Nothing of a user's is here, except what other software
/// keeps in `/Library`, `/opt/homebrew` and `/usr/local`; the latter two's `var`, where databases live, is left out.
const SYSTEM: [&str; 8] =
    ["/System", "/usr", "/bin", "/sbin", "/Library", "/Applications", "/opt/homebrew", "/private/var/db"];
/// Below those: other places the same files are reached from, and what is not the system's after all.
const NOT_SYSTEM: [&str; 4] = ["/System/Volumes/Data", "/opt/homebrew/var", "/usr/local/var", "/Library/Keychains"];

/// Where other software puts libraries, which a program that carries its own does not read.
const OTHERS_LIBRARIES: [&str; 2] = ["/opt/homebrew", "/usr/local"];

/// The services through which the system hands out cameras: the processes that drive them, and those that find them for
/// a program. Their names as macOS 26 has them.
const CAMERAS: &str = "(global-name-prefix \"com.apple.cmio.\") (global-name-prefix \"com.apple.appleh\") \
    (global-name \"com.apple.cameracaptured\") (global-name \"com.apple.videoconference.camera\") \
    (global-name \"com.apple.ptpcamerad\")";

/// The preference domains (a program's settings, which the system's preference daemon reads for it) that any program may
/// look at: the system-wide ones, which the frameworks consult for every program. Another program's, by contrast, hold
/// what that program remembers (recent servers and files, accounts, tokens some of them), so they are not readable.
const PREFERENCES: [&str; 2] = ["kCFPreferencesAnyApplication", "NSGlobalDomain"];

impl Profile {
    /// Let one file be read, and written if `write`. It need not exist yet.
    pub fn file(&mut self, path: &Path, write: bool) {
        self.files.push((path.to_owned(), false, write));
    }

    /// Let a directory and all below it be read, and written if `write`.
    pub fn tree(&mut self, path: &Path, write: bool) {
        self.files.push((path.to_owned(), true, write));
    }

    /// Let the Unix socket at `path`, or those below it, be connected or sent to.
    pub fn socket(&mut self, path: &Path) {
        self.sockets.push(path.to_owned());
    }

    /// Let the Mac's clipboard be used.
    pub fn pasteboard(&mut self) {
        self.pasteboard = true;
    }

    /// Let the preference domain `name` (`com.apple.HIToolbox`) be read, in addition to the system-wide ones. A domain is
    /// a program's identifier, and no more of them is to be given than the frameworks the machine uses look at.
    pub fn preferences(&mut self, name: &str) {
        self.domains.push(name.to_owned());
    }

    /// Let the program at `path` be started. It runs in this same sandbox.
    pub fn program(&mut self, path: &str) {
        self.programs.push(path.into());
    }

    /// Refuse every connection to the network, and the looking up of names, for a machine that has none.
    pub fn offline(&mut self) {
        self.offline = true;
    }

    /// Refuse the files of Homebrew and `/usr/local`, for a program that carries its own libraries.
    pub fn own_libraries(&mut self) {
        self.own_libraries = true;
    }

    /// Refuse no more than 1.5 did, whatever else is asked for: any program may be started, and the camera, the microphone,
    /// the network and others' libraries are not refused. For a machine with a window or 3D, which draws with the Mac's GPU from its process, until
    /// the rest has been tried with the Mac's GPU.
    pub fn as_in_1_5(&mut self) {
        self.as_in_1_5 = true;
    }

    /// Let the Mac's cameras be used, as far as the user has allowed it.
    pub fn camera(&mut self) {
        self.camera = true;
    }

    /// Let the Mac's microphone be used, as far as the user has allowed it.
    pub fn microphone(&mut self) {
        self.microphone = true;
    }

    /// The profile in the sandbox's language.
    pub fn source(&self) -> io::Result<String> {
        let mut s = String::from(
            "(version 1)\n(allow default)\n(deny file-read* file-write*)\n(allow file-read-metadata)\n\
             (allow file-read* (literal \"/\") (literal \"/private/etc\") (subpath \"/private/etc\") (literal \"/dev\"))\n\
             (allow file-read* file-write* (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/tty\") \
             (literal \"/dev/dtracehelper\"))\n\
             (allow file-read* (literal \"/dev/random\") (literal \"/dev/urandom\"))\n\
             (allow file-read* (literal \"/private/var/run/resolv.conf\"))\n",
        );
        let subpaths = |list: &[&str]| list.iter().map(|p| format!(" (subpath \"{p}\")")).collect::<String>();
        writeln!(s, "(allow file-read*{})", subpaths(&SYSTEM)).unwrap();
        writeln!(s, "(deny file-read*{})", subpaths(&NOT_SYSTEM)).unwrap();
        if self.own_libraries && !self.as_in_1_5 {
            writeln!(s, "(deny file-read*{})", subpaths(&OTHERS_LIBRARIES)).unwrap();
        }
        // After the refusals, so that a grant holds wherever it is.
        for (path, tree, write) in &self.files {
            let what = if *write { "file-read* file-write*" } else { "file-read*" };
            let filter = if *tree { "subpath" } else { "literal" };
            writeln!(s, "(allow {what} ({filter} {}))", quoted(&resolved(path))?).unwrap();
        }
        writeln!(s, "(allow file-read* (extension \"{}\"))", READ.to_str().unwrap()).unwrap();
        writeln!(s, "(allow file-read* file-write* (extension \"{}\"))", READ_WRITE.to_str().unwrap()).unwrap();

        // Other programs that would do things on our behalf. A program's own sockets, among them the control sockets
        // of other machines, are not to be connected to.
        s.push_str(if self.offline && !self.as_in_1_5 {
            "(deny network-outbound)\n\
             (allow network-outbound (remote unix-socket (literal \"/private/var/run/syslog\")))\n"
        } else {
            "(deny network-outbound (remote unix-socket))\n\
             (allow network-outbound (remote unix-socket (literal \"/private/var/run/mDNSResponder\") \
             (literal \"/private/var/run/syslog\")))\n"
        });
        for path in &self.sockets {
            let path = quoted(&resolved(path))?;
            writeln!(s, "(allow network-outbound (remote unix-socket (subpath {path})))").unwrap();
        }
        s.push_str(
            "(deny appleevent-send)\n(deny lsopen)\n(deny job-creation)\n(deny user-preference-write)\n\
             (deny user-preference-read)\n(deny file-issue-extension)\n(deny signal)\n(allow signal (target self) (target children))\n\
             (deny mach-lookup (global-name \"com.apple.SecurityServer\") (global-name \"com.apple.securityd.xpc\") \
             (global-name \"com.apple.security.agent\") (global-name \"com.apple.security.authhost\") (global-name \"com.apple.metadata.mds\"))\n",
        );
        if !self.as_in_1_5 {
            s.push_str("(deny process-exec*)\n");
            for path in &self.programs {
                writeln!(s, "(allow process-exec* (literal {}))", quoted(&resolved(path))?).unwrap();
            }
            // Whatever the user has allowed the app: the permission is the app's, and this process would use it.
            if !self.camera {
                writeln!(s, "(deny device-camera)\n(deny mach-lookup {CAMERAS})").unwrap();
            }
            if !self.microphone {
                s.push_str("(deny device-microphone)\n");
            }
        }
        // What a program has set for itself is read through the preference daemon, which asks the sandbox; the
        // daemon answers with nothing for a domain that is refused, as for one that is not there.
        let domains = PREFERENCES.iter().copied().chain(self.domains.iter().map(String::as_str));
        let domains = domains.map(quoted_name).collect::<io::Result<Vec<_>>>()?;
        writeln!(s, "(allow user-preference-read (preference-domain {}))", domains.join(" ")).unwrap();
        if !self.pasteboard {
            s.push_str("(deny mach-lookup (global-name \"com.apple.pasteboard.1\"))\n");
        }
        Ok(s)
    }

    /// Put this process, every thread of it, and every program it starts from now on into the sandbox. There is no
    /// way out. Files that are open already stay usable.
    pub fn apply(&self) -> io::Result<()> {
        let source = CString::new(self.source()?)?;
        let mut error = std::ptr::null_mut();
        // SAFETY: a null-terminated profile; flags of 0 say it is the profile itself, not a name.
        if unsafe { sandbox_init(source.as_ptr(), 0, &mut error) } == 0 {
            return Ok(());
        }
        let why = if error.is_null() {
            "sandbox_init failed".to_string()
        } else {
            // SAFETY: the message the call left, which is ours to free.
            unsafe {
                let why = CStr::from_ptr(error).to_string_lossy().into_owned();
                sandbox_free_error(error);
                why
            }
        };
        Err(io::Error::other(why))
    }
}

/// The folder the system keeps for this user's caches, which is not under the home folder.
pub fn user_cache() -> Option<PathBuf> {
    let mut path = vec![0u8; 1024];
    // SAFETY: fills `path` with a null-terminated path, and says how many bytes that took.
    let length = unsafe { libc::confstr(libc::_CS_DARWIN_USER_CACHE_DIR, path.as_mut_ptr().cast(), path.len()) };
    if length <= 1 || length > path.len() {
        return None;
    }
    path.truncate(length - 1);
    Some(PathBuf::from(<std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(path)))
}

/// `path` as the sandbox sees it: with no symlinks in it, as far as it exists.
pub fn resolved(path: &Path) -> PathBuf {
    if let Ok(real) = path.canonicalize() {
        return real;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => resolved(parent).join(name),
        (_, Some(name)) => resolved(Path::new(".")).join(name),
        _ => path.to_owned(),
    }
}

/// A path as a string of the sandbox's language.
fn quoted(path: &Path) -> io::Result<String> {
    let text = path.to_str().filter(|t| !t.chars().any(char::is_control));
    let text = text
        .ok_or_else(|| io::Error::other(format!("{} has a name the sandbox's profile cannot hold", path.display())))?;
    Ok(format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// A name as a string of the sandbox's language.
fn quoted_name(name: &str) -> io::Result<String> {
    quoted(Path::new(name))
}

/// A token with which a sandboxed process may be given `path`, and what is below it. Only a process outside the
/// sandbox can make one.
pub fn issue(path: &Path, write: bool) -> io::Result<String> {
    let path = CString::new(resolved(path).into_os_string().into_encoded_bytes())?;
    let class = if write { READ_WRITE } else { READ };
    // SAFETY: two null-terminated strings.
    let token = unsafe { sandbox_extension_issue_file(class.as_ptr(), path.as_ptr(), 0) };
    if token.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a null-terminated string that is ours to free.
    unsafe {
        let text = CStr::from_ptr(token).to_string_lossy().into_owned();
        libc::free(token.cast());
        Ok(text)
    }
}

/// A grant taken up, given back when dropped unless it is `keep`ed.
#[derive(Debug)]
pub struct Extension(i64);

impl Extension {
    pub fn consume(token: &str) -> io::Result<Extension> {
        let token = CString::new(token)?;
        // SAFETY: a null-terminated token.
        match unsafe { sandbox_extension_consume(token.as_ptr()) } {
            -1 => Err(io::Error::last_os_error()),
            handle => Ok(Extension(handle)),
        }
    }

    /// Hold the grant for as long as the process runs.
    pub fn keep(self) {
        std::mem::forget(self);
    }
}

impl Drop for Extension {
    fn drop(&mut self) {
        // SAFETY: a handle that consuming gave.
        unsafe { sandbox_extension_release(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_cannot_break_out_of_its_string() {
        assert_eq!(quoted(Path::new("/a \"b\\")).unwrap(), "\"/a \\\"b\\\\\"");
        assert!(quoted(Path::new("/a\n(allow default)")).is_err());
    }
}
