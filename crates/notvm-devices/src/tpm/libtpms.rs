//! The TPM engine: libtpms, the TCG reference implementation (`brew install libtpms`).
//!
//! Loaded at run time, so notvm builds and runs without it; a VM then has no TPM. The TPM's non-volatile state
//! (keys, counters, NV indexes) is kept in a file of its own and must travel with the disk.
use super::Engine;
use crate::sealed::{self, Purpose, Sealer};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::path::PathBuf;
use std::sync::Mutex;

const LIBRARY: (&str, &str) = ("libtpms.0.dylib", "/opt/homebrew/opt/libtpms/lib/libtpms.0.dylib");

const TPM_SUCCESS: u32 = 0;
const TPM_FAIL: u32 = 9;
/// What the load callback answers when there is nothing saved: manufacture a new TPM.
const TPM_RETRY: u32 = 0x800;
const VERSION_2: c_int = 1;
/// Kinds of state, as `TPMLIB_GetState` and `TPMLIB_SetState` name them.
const PERMANENT_STATE: c_int = 1 << 0;
const VOLATILE_STATE: c_int = 1 << 1;
/// The one of the library's blobs that outlives a power cycle.
const PERMANENT: &[u8] = b"permall";

#[repr(C)]
struct Callbacks {
    size: c_int,
    nvram_init: extern "C" fn() -> u32,
    nvram_load: extern "C" fn(*mut *mut u8, *mut u32, u32, *const c_char) -> u32,
    nvram_store: extern "C" fn(*const u8, u32, u32, *const c_char) -> u32,
    nvram_delete: extern "C" fn(u32, *const c_char, u8) -> u32,
    io_init: Option<extern "C" fn() -> u32>,
    io_locality: Option<extern "C" fn(*mut u32, u32) -> u32>,
    io_physical_presence: Option<extern "C" fn(*mut u8, u32) -> u32>,
}

type Process = unsafe extern "C" fn(*mut *mut u8, *mut u32, *mut u32, *mut u8, u32) -> u32;

/// The saved state. libtpms is one TPM per process and its callbacks carry no context, hence a static.
struct State {
    permanent: Option<Vec<u8>>,
    file: Option<PathBuf>,
    /// The file is sealed with this, beside an encrypted disk.
    key: Option<&'static Sealer>,
}

static STATE: Mutex<State> = Mutex::new(State { permanent: None, file: None, key: None });

fn is_permanent(name: *const c_char) -> bool {
    // SAFETY: libtpms passes a NUL-terminated name.
    unsafe { CStr::from_ptr(name) }.to_bytes() == PERMANENT
}

extern "C" fn nvram_init() -> u32 {
    TPM_SUCCESS
}

extern "C" fn nvram_load(data: *mut *mut u8, len: *mut u32, _tpm: u32, name: *const c_char) -> u32 {
    let state = STATE.lock().unwrap();
    let Some(blob) = state.permanent.as_ref().filter(|_| is_permanent(name)) else { return TPM_RETRY };
    // SAFETY: the library frees this with free(), and the pointers are its out-parameters.
    unsafe {
        let copy = libc::malloc(blob.len()) as *mut u8;
        if copy.is_null() {
            return TPM_FAIL;
        }
        std::ptr::copy_nonoverlapping(blob.as_ptr(), copy, blob.len());
        *data = copy;
        *len = blob.len() as u32;
    }
    TPM_SUCCESS
}

extern "C" fn nvram_store(data: *const u8, len: u32, _tpm: u32, name: *const c_char) -> u32 {
    if !is_permanent(name) {
        return TPM_SUCCESS;
    }
    // SAFETY: `len` bytes at `data`, as the library says.
    let blob = unsafe { std::slice::from_raw_parts(data, len as usize) }.to_vec();
    let mut state = STATE.lock().unwrap();
    if let Some(file) = &state.file {
        let write = || match state.key {
            Some(key) => write_state(file, &key.seal(Purpose::Tpm, &blob)?),
            None => write_state(file, &blob),
        };
        if let Err(e) = write() {
            eprintln!("tpm: cannot save {}: {e}", file.display());
            return TPM_FAIL;
        }
    }
    state.permanent = Some(blob);
    TPM_SUCCESS
}

/// Write `blob` beside `file` and rename it over, so that a crash or a power cut leaves the old state or the new
/// one. The temporary file is made new (a left-over one, or a link put there, is removed and not followed) and
/// private, and the state keeps the mode of the file it replaces.
fn write_state(file: &std::path::Path, blob: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let new = file.with_extension("tpm-new");
    match std::fs::remove_file(&new) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&new)?;
    let finish = |out: &mut std::fs::File| {
        if let Ok(old) = std::fs::metadata(file) {
            out.set_permissions(std::fs::Permissions::from_mode(old.permissions().mode() & 0o7777))?;
        }
        std::io::Write::write_all(out, blob)?;
        out.sync_all()?;
        std::fs::rename(&new, file)
    };
    finish(&mut out).inspect_err(|_| drop(std::fs::remove_file(&new)))
}

/// The state in a file's `bytes`: as they are, or what was sealed in them.
fn unsealed(bytes: Vec<u8>, key: Option<&Sealer>) -> std::io::Result<Option<Vec<u8>>> {
    Ok(match key {
        _ if bytes.is_empty() => None,
        Some(key) => Some(key.open(Purpose::Tpm, &bytes)?),
        None => Some(bytes),
    })
}

extern "C" fn nvram_delete(_tpm: u32, _name: *const c_char, _must_exist: u8) -> u32 {
    TPM_SUCCESS
}

type GetState = unsafe extern "C" fn(c_int, *mut *mut u8, *mut u32) -> u32;
type SetState = unsafe extern "C" fn(c_int, *const u8, u32) -> u32;

pub struct Libtpms {
    process: Process,
    get_state: GetState,
    set_state: SetState,
    init: unsafe extern "C" fn() -> u32,
    terminate: unsafe extern "C" fn(),
    response: *mut u8,
    capacity: u32,
}

/// The library is only reached through `&mut self`, under the bus's lock on the device.
unsafe impl Send for Libtpms {}

impl Libtpms {
    /// Power on the TPM whose state is in `file`. With `save` false it starts from that state and keeps changes
    /// to itself. Call once per process.
    pub fn open(file: Option<PathBuf>, save: bool) -> Result<Libtpms, String> {
        if let Some(f) = &file {
            let mut state = STATE.lock().unwrap();
            let about = |e: std::io::Error| format!("{}: {e}", f.display());
            let bytes = match std::fs::read(f) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(about(e)),
            };
            state.key = sealed::for_contents(&bytes).map_err(about)?;
            state.permanent = unsealed(bytes, state.key).map_err(about)?;
            state.file = save.then(|| f.clone());
        }
        // SAFETY: loading a library and looking up symbols whose signatures are those of libtpms 0.10.
        unsafe {
            let lib = crate::dylib::open(LIBRARY.0, LIBRARY.1);
            if lib.is_null() {
                return Err("libtpms is not installed (brew install libtpms)".into());
            }
            let sym = |name: &CStr| -> Result<*mut c_void, String> {
                let p = libc::dlsym(lib, name.as_ptr());
                (!p.is_null()).then_some(p).ok_or_else(|| format!("libtpms has no {name:?}"))
            };
            let choose: unsafe extern "C" fn(c_int) -> u32 = std::mem::transmute(sym(c"TPMLIB_ChooseTPMVersion")?);
            let register: unsafe extern "C" fn(*const Callbacks) -> u32 =
                std::mem::transmute(sym(c"TPMLIB_RegisterCallbacks")?);
            let init: unsafe extern "C" fn() -> u32 = std::mem::transmute(sym(c"TPMLIB_MainInit")?);
            let process: Process = std::mem::transmute(sym(c"TPMLIB_Process")?);
            let get_state: GetState = std::mem::transmute(sym(c"TPMLIB_GetState")?);
            let set_state: SetState = std::mem::transmute(sym(c"TPMLIB_SetState")?);
            let terminate: unsafe extern "C" fn() = std::mem::transmute(sym(c"TPMLIB_Terminate")?);
            // The library copies the table.
            let callbacks = Callbacks {
                size: std::mem::size_of::<Callbacks>() as c_int,
                nvram_init,
                nvram_load,
                nvram_store,
                nvram_delete,
                io_init: None,
                io_locality: None,
                io_physical_presence: None,
            };
            for (what, result) in
                [("version", choose(VERSION_2)), ("callbacks", register(&callbacks)), ("start", init())]
            {
                if result != TPM_SUCCESS {
                    return Err(format!("libtpms: {what} failed with {result:#x}"));
                }
            }
            Ok(Libtpms { process, get_state, set_state, init, terminate, response: std::ptr::null_mut(), capacity: 0 })
        }
    }
}

impl Engine for Libtpms {
    fn save(&mut self) -> Result<Vec<u8>, String> {
        let (mut data, mut len) = (std::ptr::null_mut(), 0);
        // SAFETY: the library allocates the blob, which is ours to free.
        unsafe {
            let result = (self.get_state)(VOLATILE_STATE, &mut data, &mut len);
            if result != TPM_SUCCESS || data.is_null() {
                return Err(format!("libtpms: cannot save the TPM ({result:#x})"));
            }
            let state = std::slice::from_raw_parts(data, len as usize).to_vec();
            libc::free(data.cast());
            Ok(state)
        }
    }

    fn restore(&mut self, state: &[u8]) -> Result<(), String> {
        let permanent = STATE.lock().unwrap().permanent.clone().ok_or("the TPM's own file is missing")?;
        // SAFETY: the TPM is stopped while it is given its state, the permanent one first, as the library asks. It
        // copies both.
        let results = unsafe {
            (self.terminate)();
            [
                (self.set_state)(PERMANENT_STATE, permanent.as_ptr(), permanent.len() as u32),
                (self.set_state)(VOLATILE_STATE, state.as_ptr(), state.len() as u32),
                (self.init)(),
            ]
        };
        match results.into_iter().find(|&r| r != TPM_SUCCESS) {
            Some(result) => Err(format!("libtpms does not take the saved TPM ({result:#x})")),
            None => Ok(()),
        }
    }

    fn process(&mut self, command: &[u8]) -> Vec<u8> {
        let mut command = command.to_vec();
        let mut len = 0u32;
        // SAFETY: the library allocates and grows `response`, which we hand back to it each time.
        let result = unsafe {
            (self.process)(&mut self.response, &mut len, &mut self.capacity, command.as_mut_ptr(), command.len() as u32)
        };
        if result != TPM_SUCCESS || self.response.is_null() {
            // TPM_RC_FAILURE, without sessions.
            return vec![0x80, 0x01, 0, 0, 0, 10, 0, 0, 0x01, 0x01];
        }
        // SAFETY: `len` bytes of the response were just written.
        unsafe { std::slice::from_raw_parts(self.response, len as usize) }.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the library, so it is skipped where there is none (CI).
    #[test]
    fn a_real_tpm_starts_saves_and_answers() {
        if !std::path::Path::new(LIBRARY.1).exists() {
            return;
        }
        let file = std::env::temp_dir().join(format!("notvm-tpm-test-{}", std::process::id()));
        let mut tpm = Libtpms::open(Some(file.clone()), true).unwrap();
        // TPM2_Startup(CLEAR), then TPM2_GetRandom(16).
        let ok = tpm.process(&[0x80, 0x01, 0, 0, 0, 12, 0, 0, 0x01, 0x44, 0, 0]);
        assert_eq!(&ok[6..10], &[0, 0, 0, 0]);
        let random = tpm.process(&[0x80, 0x01, 0, 0, 0, 12, 0, 0, 0x01, 0x7b, 0, 16]);
        assert_eq!((random.len(), &random[6..10]), (28, &[0, 0, 0, 0][..]));
        assert!(std::fs::metadata(&file).unwrap().len() > 0);
        // Saved and given back, it is still a started TPM: starting it again is refused, which a new one would not.
        let saved = tpm.save().unwrap();
        tpm.restore(&saved).unwrap();
        let again = tpm.process(&[0x80, 0x01, 0, 0, 0, 12, 0, 0, 0x01, 0x44, 0, 0]);
        assert_eq!(&again[6..10], &[0, 0, 0x01, 0x00], "TPM_RC_INITIALIZE");
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_sealed_state_is_read_only_with_its_key() {
        let key = Sealer::new(&[9; 64]);
        let sealed = key.seal(Purpose::Tpm, b"state").unwrap();
        assert_eq!(unsealed(sealed.clone(), Some(&key)).unwrap().unwrap(), b"state");
        assert!(unsealed(sealed, Some(&Sealer::new(&[8; 64]))).is_err());
        assert!(unsealed(b"state".to_vec(), Some(&key)).is_err());
        assert_eq!(unsealed(Vec::new(), Some(&key)).unwrap(), None);
    }

    #[test]
    fn the_state_is_written_private_through_a_new_file_and_no_link_is_followed() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("notvm-tpm-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, victim) = (dir.join("disk.tpm"), dir.join("victim"));
        std::fs::write(&victim, b"mine").unwrap();
        // The predictable name is a link to a file of someone's.
        std::os::unix::fs::symlink(&victim, dir.join("disk.tpm-new")).unwrap();
        write_state(&file, b"state").unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"mine");
        assert_eq!(std::fs::read(&file).unwrap(), b"state");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!dir.join("disk.tpm-new").exists());
        // A state file that is there keeps its mode.
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        write_state(&file, b"newer").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"newer");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o640);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
