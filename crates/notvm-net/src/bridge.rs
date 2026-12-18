//! Bridged mode: the guest's adapter on the Mac's own network, through Apple's vmnet.framework in its bridged mode.
//! The guest gets its own address from the router's DHCP server rather than one from the NAT.
//!
//! vmnet is loaded when it is wanted (`dlopen`), not linked, and it is used through its C interface with the one
//! Objective-C thing it asks for, blocks, made by hand: the handlers need nothing from where they are made, so each is
//! a "global" block (a constant that is never copied). vmnet only starts for a process that is root or holds the
//! restricted entitlement `com.apple.vm.networking`; notvm is not signed with it, so it has to be run with `sudo`,
//! and [`describe_failure`] says so when vmnet refuses.
//!
//! What can be tried without vmnet is here too: the checks of the interface's name, the words for what vmnet answers,
//! and [`Link`], the wire the guest's frames go through, which the tests stand in for.
use std::ffi::{c_char, c_int, c_ulong, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// What takes the frames that come in from the network: it answers whether the guest is still there to take more.
pub type Deliver = Box<dyn Fn(&[u8]) -> bool + Send + Sync>;

/// The wire between the guest's network adapter and the network: what a bridge gives [`crate::nat::Nat`].
pub trait Link: Send + Sync {
    /// Put one Ethernet frame of the guest's on the network. Never waits long: it is called by the guest's processors.
    fn send(&self, frame: &[u8]);
    /// From now on, hand `deliver` every frame that arrives from the network, until it answers that the guest is gone.
    fn on_receive(&self, deliver: Deliver);
}

/// The wire for a machine on `name`: the relay that the process which started this one left, when it was started with
/// root and gave root up (see [`crate::relay`]), or else vmnet directly, for a process that is allowed to use it.
pub fn attach(name: &str) -> Result<Arc<dyn Link>, String> {
    validate_name(name)?;
    match crate::relay::Relay::inherited()? {
        Some(relay) => {
            eprintln!(
                "notvm: bridged to {name} through the bridge process, which is the only part that has root (MAC reported {})",
                relay.mac().unwrap_or("none")
            );
            Ok(Arc::new(relay))
        }
        None => Ok(Arc::new(Bridge::start(name)?)),
    }
}

/// What the bridge process does, as root: start vmnet on `name`, say so (or why not) as the first line on `stream`,
/// and then move frames between vmnet and `stream` until the machine's side closes it.
pub fn run_relay(name: &str, mut stream: std::os::unix::net::UnixStream) -> Result<(), String> {
    use std::io::Write;
    let started = check_exists(name, &interfaces()).and_then(|()| Bridge::start(name));
    let hello = started
        .as_ref()
        .map(|b| crate::relay::Hello { packet: b.packet_size(), mac: b.mac().map(str::to_string) })
        .map_err(|e| e.clone());
    let told = stream.write_all(crate::relay::hello_line(&hello).as_bytes());
    let bridge = started?;
    told.map_err(|e| format!("the machine's process is gone: {e}"))?;
    let packet = bridge.packet_size();
    crate::relay::serve(stream, &bridge, packet).map_err(|e| e.to_string())
}

/// The longest name of an interface (`IFNAMSIZ` less the terminator).
const NAME_MAX: usize = 15;

/// Whether `name` can be the name of one of the Mac's interfaces. The name is the user's, and goes to the system as it
/// is: only letters, digits and `.`, `_`, `-`, as macOS names them (`en0`, `bridge0`), nothing else.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("the name of an interface is missing (for example en0)".into());
    }
    if name.len() > NAME_MAX {
        return Err(format!("{name:?} is too long to be the name of an interface (at most {NAME_MAX} characters)"));
    }
    if !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(format!(
            "{name:?} is not the name of an interface: it is letters and digits, like en0 (see `networksetup -listallhardwareports`)"
        ));
    }
    if name.starts_with("lo") && name[2..].bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{name} is the loopback: there is no LAN to bridge to on it"));
    }
    Ok(())
}

/// Check `name` against the interfaces the Mac `has`.
pub fn check_exists(name: &str, has: &[String]) -> Result<(), String> {
    validate_name(name)?;
    if has.iter().any(|have| have == name) {
        return Ok(());
    }
    let list = if has.is_empty() { "none".to_string() } else { has.join(", ") };
    Err(format!("this Mac has no network interface named {name} (it has: {list})"))
}

/// The names of the Mac's interfaces that are up, without the loopback, in order and once each.
pub fn interfaces() -> Vec<String> {
    let mut names = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: fills `list` with a list that is freed below.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return names;
    }
    let mut at = list;
    while !at.is_null() {
        // SAFETY: `at` is an element of the list getifaddrs made, which lives until freeifaddrs.
        let entry = unsafe { &*at };
        // SAFETY: the name is a terminated string.
        let name = unsafe { CStr::from_ptr(entry.ifa_name) }.to_string_lossy().into_owned();
        if entry.ifa_flags & libc::IFF_LOOPBACK as u32 == 0 && !names.contains(&name) {
            names.push(name);
        }
        at = entry.ifa_next;
    }
    // SAFETY: the list is not used again.
    unsafe { libc::freeifaddrs(list) };
    names
}

// What vmnet answers with (vmnet_return_t), and how it is asked.
const VMNET_SUCCESS: u32 = 1000;
const VMNET_FAILURE: u32 = 1001;
const VMNET_MEM_FAILURE: u32 = 1002;
const VMNET_INVALID_ARGUMENT: u32 = 1003;
const VMNET_SETUP_INCOMPLETE: u32 = 1004;
const VMNET_INVALID_ACCESS: u32 = 1005;
const VMNET_SHARING_SERVICE_BUSY: u32 = 1009;
const VMNET_NOT_AUTHORIZED: u32 = 1010;
const VMNET_BRIDGED_MODE: u64 = 1002;
const VMNET_PACKETS_AVAILABLE: u32 = 1;

/// The words for vmnet's refusal to start the interface `name` with `status`. `root` is whether this process is root,
/// which is what vmnet looks at together with the entitlement `com.apple.vm.networking`.
pub fn describe_failure(status: Option<u32>, name: &str, root: bool) -> String {
    let code = status.map_or_else(|| "no answer".to_string(), |s| format!("status {s}"));
    let access = format!(
        "vmnet refused to start a bridge on {name} ({code}). Bridged mode needs root or the entitlement \
         com.apple.vm.networking, and notvm has been signed without that entitlement (Apple has to grant it) and is \
         not running as root. Run it with sudo: sudo notvm … --bridge {name}"
    );
    match status {
        Some(VMNET_NOT_AUTHORIZED | VMNET_INVALID_ACCESS) => access,
        Some(VMNET_FAILURE) | None if !root => access,
        Some(VMNET_FAILURE) | None => format!(
            "vmnet refused to start a bridge on {name} ({code}) although notvm runs as root. Is {name} up and on a \
             network (a Wi-Fi interface has to have joined one)? Only an interface with a link can be bridged"
        ),
        Some(VMNET_INVALID_ARGUMENT) => {
            format!("vmnet does not take {name} to bridge to ({code}): use an Ethernet or Wi-Fi interface such as en0")
        }
        Some(VMNET_SHARING_SERVICE_BUSY) => {
            format!("vmnet is busy ({code}): Internet Sharing may be starting; try again in a moment")
        }
        Some(VMNET_MEM_FAILURE) => format!("vmnet is out of memory ({code})"),
        Some(VMNET_SETUP_INCOMPLETE) => format!("vmnet could not finish setting up the bridge on {name} ({code})"),
        Some(_) => format!("vmnet refused to start a bridge on {name} ({code})"),
    }
}

// ---- blocks: just enough of the Objective-C ABI for a constant block that vmnet calls --------------------------------

#[repr(C)]
struct Descriptor {
    reserved: c_ulong,
    size: c_ulong,
}

/// A block with no captured variables: its function is given the block itself first, then the arguments.
#[repr(C)]
struct Block<F> {
    isa: *const c_void,
    flags: c_int,
    reserved: c_int,
    invoke: F,
    descriptor: *const Descriptor,
}

// SAFETY: a constant, whose pointers are to other constants.
unsafe impl<F> Sync for Block<F> {}

/// `BLOCK_IS_GLOBAL`: never copied or freed.
const BLOCK_IS_GLOBAL: c_int = 1 << 28;

static DESCRIPTOR: Descriptor = Descriptor { reserved: 0, size: size_of::<Block<extern "C" fn()>>() as c_ulong };

extern "C" {
    static _NSConcreteGlobalBlock: [*const c_void; 32];
    fn xpc_dictionary_create(keys: *const *const c_char, values: *const *mut c_void, count: usize) -> *mut c_void;
    fn xpc_dictionary_set_uint64(dictionary: *mut c_void, key: *const c_char, value: u64);
    fn xpc_dictionary_set_string(dictionary: *mut c_void, key: *const c_char, value: *const c_char);
    fn xpc_dictionary_set_bool(dictionary: *mut c_void, key: *const c_char, value: bool);
    fn xpc_dictionary_get_string(dictionary: *mut c_void, key: *const c_char) -> *const c_char;
    fn xpc_dictionary_get_uint64(dictionary: *mut c_void, key: *const c_char) -> u64;
    fn xpc_release(object: *mut c_void);
    fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
    fn dispatch_release(object: *mut c_void);
}

macro_rules! block {
    ($invoke:expr) => {
        Block {
            isa: (&raw const _NSConcreteGlobalBlock).cast(),
            flags: BLOCK_IS_GLOBAL,
            reserved: 0,
            invoke: $invoke,
            descriptor: &DESCRIPTOR,
        }
    };
}

/// What vmnet reported when the interface started.
#[derive(Default, Clone)]
struct Started {
    status: Option<u32>,
    mac: Option<String>,
    mtu: u64,
    max_packet: u64,
}

/// A wait for something a handler on another thread sets. vmnet calls handlers without saying which interface they
/// are for, so there is one set of these, and one bridge to a process.
struct Mailbox<T> {
    slot: Mutex<Option<T>>,
    arrived: Condvar,
}

impl<T> Mailbox<T> {
    const fn new() -> Self {
        Mailbox { slot: Mutex::new(None), arrived: Condvar::new() }
    }
    fn put(&self, value: T) {
        *self.slot.lock().unwrap() = Some(value);
        self.arrived.notify_all();
    }
    fn take(&self, timeout: Duration) -> Option<T> {
        let guard = self.slot.lock().unwrap();
        let (mut guard, _) = self.arrived.wait_timeout_while(guard, timeout, |slot| slot.is_none()).unwrap();
        guard.take()
    }
}

static STARTED: Mailbox<Started> = Mailbox::new();
static STOPPED: Mailbox<()> = Mailbox::new();
/// Set when vmnet says frames are waiting.
static WAITING: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
/// Whether a bridge has been made in this process.
static TAKEN: AtomicBool = AtomicBool::new(false);
/// The names vmnet uses in its answers, which the loaded library says (`vmnet_mac_address_key` and the rest).
static KEYS: Mutex<Option<Keys>> = Mutex::new(None);

#[derive(Clone, Copy)]
struct Keys {
    mac: *const c_char,
    mtu: *const c_char,
    max_packet: *const c_char,
}

// SAFETY: the pointers are to strings in the loaded library, which stays loaded.
unsafe impl Send for Keys {}

extern "C" fn started(_block: *mut c_void, status: u32, parameters: *mut c_void) {
    let mut result = Started { status: Some(status), ..Default::default() };
    if status == VMNET_SUCCESS && !parameters.is_null() {
        if let Some(keys) = *KEYS.lock().unwrap() {
            // SAFETY: `parameters` is the dictionary vmnet passed, valid during this call; the keys are strings.
            unsafe {
                let mac = xpc_dictionary_get_string(parameters, keys.mac);
                if !mac.is_null() {
                    result.mac = Some(CStr::from_ptr(mac).to_string_lossy().into_owned());
                }
                result.mtu = xpc_dictionary_get_uint64(parameters, keys.mtu);
                result.max_packet = xpc_dictionary_get_uint64(parameters, keys.max_packet);
            }
        }
    }
    STARTED.put(result);
}

extern "C" fn event(_block: *mut c_void, _event: u32, _info: *mut c_void) {
    *WAITING.0.lock().unwrap() = true;
    WAITING.1.notify_all();
}

extern "C" fn stopped(_block: *mut c_void, _status: u32) {
    STOPPED.put(());
}

static START_BLOCK: Block<extern "C" fn(*mut c_void, u32, *mut c_void)> = block!(started);
static EVENT_BLOCK: Block<extern "C" fn(*mut c_void, u32, *mut c_void)> = block!(event);
static STOP_BLOCK: Block<extern "C" fn(*mut c_void, u32)> = block!(stopped);

// ---- vmnet itself ---------------------------------------------------------------------------------------------------

#[repr(C)]
struct PacketDescriptor {
    size: usize,
    iov: *mut libc::iovec,
    iov_count: u32,
    flags: u32,
}

type Start = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void) -> *mut c_void;
type SetEventCallback = unsafe extern "C" fn(*mut c_void, u32, *mut c_void, *const c_void) -> u32;
type Stop = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void) -> u32;
type Packets = unsafe extern "C" fn(*mut c_void, *mut PacketDescriptor, *mut c_int) -> u32;

struct Functions {
    start: Start,
    set_event_callback: SetEventCallback,
    stop: Stop,
    read: Packets,
    write: Packets,
}

const VMNET: &str = "/System/Library/Frameworks/vmnet.framework/vmnet";

/// What the loaded library says its key `name` is, or `fallback` if it does not export it.
fn key(library: *mut c_void, name: &str, fallback: &'static CStr) -> *const c_char {
    let Ok(symbol) = CString::new(name) else { return fallback.as_ptr() };
    // SAFETY: looks a name up in a loaded library.
    let at = unsafe { libc::dlsym(library, symbol.as_ptr()) };
    if at.is_null() {
        return fallback.as_ptr();
    }
    // SAFETY: the symbol is a variable that holds a `const char *`.
    unsafe { *at.cast::<*const c_char>() }
}

fn load() -> Result<(*mut c_void, Functions), String> {
    let path = CString::new(VMNET).unwrap();
    // SAFETY: loads a system library by its path.
    let library = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW) };
    if library.is_null() {
        return Err(format!("vmnet.framework could not be loaded from {VMNET}"));
    }
    let find = |name: &str| -> Result<*mut c_void, String> {
        let symbol = CString::new(name).unwrap();
        // SAFETY: looks a name up in a loaded library.
        let at = unsafe { libc::dlsym(library, symbol.as_ptr()) };
        if at.is_null() {
            Err(format!("vmnet.framework has no {name}"))
        } else {
            Ok(at)
        }
    };
    // SAFETY: each is a function of vmnet with the signature given by its type here (see <vmnet/vmnet.h>).
    let functions = unsafe {
        Functions {
            start: std::mem::transmute::<*mut c_void, Start>(find("vmnet_start_interface")?),
            set_event_callback: std::mem::transmute::<*mut c_void, SetEventCallback>(find(
                "vmnet_interface_set_event_callback",
            )?),
            stop: std::mem::transmute::<*mut c_void, Stop>(find("vmnet_stop_interface")?),
            read: std::mem::transmute::<*mut c_void, Packets>(find("vmnet_read")?),
            write: std::mem::transmute::<*mut c_void, Packets>(find("vmnet_write")?),
        }
    };
    Ok((library, functions))
}

/// The most frames taken from vmnet in one call.
const BATCH: usize = 32;
/// Room for a frame: the most vmnet says it carries, but never less than an Ethernet frame with a VLAN tag.
const LEAST_PACKET: usize = 1518;

struct Shared {
    functions: Functions,
    interface: *mut c_void,
    queue: *mut c_void,
    /// Frames are written one at a time.
    writing: Mutex<()>,
    closed: AtomicBool,
    packet: usize,
    deliver: Mutex<Option<Deliver>>,
}

// SAFETY: the interface and queue are handles vmnet and libdispatch let any thread use; what is written is held in `writing`.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

/// A guest's attachment to the Mac's network through vmnet's bridged mode.
pub struct Bridge {
    shared: Arc<Shared>,
    mac: Option<String>,
    reader: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Bridge {
    /// Start a bridge to the interface `name` (en0 and the like). Needs root, or the entitlement
    /// `com.apple.vm.networking`; says plainly what to do if vmnet refuses. One to a process.
    pub fn start(name: &str) -> Result<Bridge, String> {
        check_exists(name, &interfaces())?;
        if TAKEN.swap(true, Ordering::SeqCst) {
            return Err("a machine has one bridge, and this process has one already".into());
        }
        let made = Self::open(name);
        if made.is_err() {
            TAKEN.store(false, Ordering::SeqCst);
        }
        made
    }

    fn open(name: &str) -> Result<Bridge, String> {
        // SAFETY: only reads who we are.
        let root = unsafe { libc::geteuid() } == 0;
        let (library, functions) = load()?;
        *KEYS.lock().unwrap() = Some(Keys {
            mac: key(library, "vmnet_mac_address_key", c"vmnet.mac_address"),
            mtu: key(library, "vmnet_mtu_key", c"vmnet.mtu"),
            max_packet: key(library, "vmnet_max_packet_size_key", c"vmnet.max_packet_size"),
        });
        let interface_name = CString::new(name).map_err(|_| "the name of the interface has a NUL in it".to_string())?;
        // SAFETY: a dictionary made empty, then filled with keys the library names and values of the type each wants.
        let (description, queue) = unsafe {
            let description = xpc_dictionary_create(std::ptr::null(), std::ptr::null(), 0);
            xpc_dictionary_set_uint64(
                description,
                key(library, "vmnet_operation_mode_key", c"vmnet.operation_mode"),
                VMNET_BRIDGED_MODE,
            );
            xpc_dictionary_set_string(
                description,
                key(library, "vmnet_shared_interface_name_key", c"vmnet.shared_interface_name"),
                interface_name.as_ptr(),
            );
            // The guest has an address of its own and says it in its frames: vmnet is not to give it another one,
            // where this version of macOS knows to ask.
            let allocate = libc::dlsym(library, c"vmnet_allocate_mac_address_key".as_ptr());
            if !allocate.is_null() {
                xpc_dictionary_set_bool(description, *allocate.cast::<*const c_char>(), false);
            }
            (description, dispatch_queue_create(c"notvm.vmnet".as_ptr(), std::ptr::null()))
        };
        // Whatever an earlier try left.
        let _ = STARTED.take(Duration::ZERO);
        // SAFETY: the description and queue are valid; the block is a constant that lives for ever.
        let interface = unsafe { (functions.start)(description, queue, (&raw const START_BLOCK).cast()) };
        // SAFETY: vmnet has taken what it needs of the description.
        unsafe { xpc_release(description) };
        if interface.is_null() {
            // SAFETY: the queue is ours.
            unsafe { dispatch_release(queue) };
            return Err(describe_failure(None, name, root));
        }
        let Some(result) = STARTED.take(Duration::from_secs(30)) else {
            return Err(format!("vmnet did not answer in 30 seconds when asked to bridge to {name}"));
        };
        if result.status != Some(VMNET_SUCCESS) {
            // SAFETY: the queue is ours.
            unsafe { dispatch_release(queue) };
            return Err(describe_failure(result.status, name, root));
        }
        let packet = (result.max_packet as usize).max(LEAST_PACKET);
        let shared = Arc::new(Shared {
            functions,
            interface,
            queue,
            writing: Mutex::new(()),
            closed: AtomicBool::new(false),
            packet,
            deliver: Mutex::new(None),
        });
        // SAFETY: the interface was started above; the block is a constant.
        let status = unsafe {
            (shared.functions.set_event_callback)(
                interface,
                VMNET_PACKETS_AVAILABLE,
                queue,
                (&raw const EVENT_BLOCK).cast(),
            )
        };
        if status != VMNET_SUCCESS {
            return Err(format!("vmnet would not say when frames arrive (status {status})"));
        }
        eprintln!(
            "notvm: bridged to {name} through vmnet (MAC reported {}, MTU {})",
            result.mac.as_deref().unwrap_or("none"),
            result.mtu
        );
        let thread = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("vmnet".into())
                .spawn(move || shared.read_loop())
                .map_err(|e| e.to_string())?
        };
        Ok(Bridge { shared, mac: result.mac, reader: Mutex::new(Some(thread)) })
    }

    /// The longest frame vmnet takes and gives.
    pub fn packet_size(&self) -> usize {
        self.shared.packet
    }

    /// The address vmnet says it has for the interface, if it says one.
    pub fn mac(&self) -> Option<&str> {
        self.mac.as_deref()
    }
}

impl Shared {
    fn read_loop(self: Arc<Self>) {
        let mut buffers = vec![vec![0u8; self.packet]; BATCH];
        loop {
            {
                let mut waiting = WAITING.0.lock().unwrap();
                // A frame that arrived with no event to say so is found after a second at the latest.
                while !*waiting && !self.closed.load(Ordering::SeqCst) {
                    let (guard, timeout) = WAITING.1.wait_timeout(waiting, Duration::from_secs(1)).unwrap();
                    waiting = guard;
                    if timeout.timed_out() {
                        break;
                    }
                }
                *waiting = false;
            }
            while !self.closed.load(Ordering::SeqCst) {
                match self.read_some(&mut buffers) {
                    Some(true) => {}
                    Some(false) => break,
                    None => return,
                }
            }
            if self.closed.load(Ordering::SeqCst) {
                return;
            }
        }
    }

    /// Take what is waiting at vmnet and hand it on. `Some(true)` if there may be more, `None` once the guest is gone.
    fn read_some(&self, buffers: &mut [Vec<u8>]) -> Option<bool> {
        let mut iovecs: Vec<libc::iovec> =
            buffers.iter_mut().map(|b| libc::iovec { iov_base: b.as_mut_ptr().cast(), iov_len: b.len() }).collect();
        let mut descriptors: Vec<PacketDescriptor> =
            iovecs.iter_mut().map(|iov| PacketDescriptor { size: iov.iov_len, iov, iov_count: 1, flags: 0 }).collect();
        let mut count = descriptors.len() as c_int;
        // SAFETY: `count` descriptors, each with one buffer of the size it says, all alive during the call.
        let status = unsafe { (self.functions.read)(self.interface, descriptors.as_mut_ptr(), &mut count) };
        if status != VMNET_SUCCESS || count <= 0 {
            return Some(false);
        }
        let deliver = self.deliver.lock().unwrap();
        for (descriptor, buffer) in descriptors.iter().zip(buffers.iter()).take(count as usize) {
            let frame = &buffer[..descriptor.size.min(buffer.len())];
            if let Some(deliver) = deliver.as_ref() {
                if !deliver(frame) {
                    return None;
                }
            }
        }
        Some(count as usize == BATCH)
    }
}

impl Link for Bridge {
    fn send(&self, frame: &[u8]) {
        if frame.len() < 14 || frame.len() > self.shared.packet || self.shared.closed.load(Ordering::SeqCst) {
            return;
        }
        let _one_at_a_time = self.shared.writing.lock().unwrap();
        let mut iov = libc::iovec { iov_base: frame.as_ptr().cast_mut().cast(), iov_len: frame.len() };
        let mut descriptor = PacketDescriptor { size: frame.len(), iov: &mut iov, iov_count: 1, flags: 0 };
        let mut count: c_int = 1;
        // SAFETY: one descriptor with one buffer holding the frame, alive during the call; vmnet only reads it.
        // A frame that is refused is dropped, as a busy network drops it.
        unsafe { (self.shared.functions.write)(self.shared.interface, &mut descriptor, &mut count) };
    }

    fn on_receive(&self, deliver: Deliver) {
        *self.shared.deliver.lock().unwrap() = Some(deliver);
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        WAITING.1.notify_all();
        if let Some(reader) = self.reader.lock().unwrap().take() {
            let _ = reader.join();
        }
        let _ = STOPPED.take(Duration::ZERO);
        // SAFETY: the reader is gone, so nothing else uses the interface; the block is a constant.
        let status = unsafe {
            (self.shared.functions.stop)(self.shared.interface, self.shared.queue, (&raw const STOP_BLOCK).cast())
        };
        if status == VMNET_SUCCESS {
            let _ = STOPPED.take(Duration::from_secs(2));
        }
        // SAFETY: the queue is ours, and vmnet has stopped using it.
        unsafe { dispatch_release(self.shared.queue) };
        TAKEN.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_interfaces_are_checked_before_they_go_anywhere() {
        for good in ["en0", "en12", "bridge0", "vlan0.1", "a-b_c"] {
            assert!(validate_name(good).is_ok(), "{good}");
        }
        let too_long = "e".repeat(16);
        for bad in ["", "0en", "en 0", "en0;rm", "../en0", "en0\n", "é0", "-en0", too_long.as_str(), "lo0", "en0/"] {
            assert!(validate_name(bad).is_err(), "{bad:?}");
        }
        assert!(validate_name(&"e".repeat(15)).is_ok());
    }

    #[test]
    fn an_interface_the_mac_does_not_have_is_named_with_the_ones_it_has() {
        let has = vec!["en0".to_string(), "en1".to_string()];
        assert!(check_exists("en1", &has).is_ok());
        let e = check_exists("en7", &has).unwrap_err();
        assert!(e.contains("en7") && e.contains("en0, en1"), "{e}");
        assert!(check_exists("en0", &[]).unwrap_err().contains("none"));
        // A bad name is said to be bad, not missing.
        assert!(check_exists("a b", &has).unwrap_err().contains("not the name"));
    }

    #[test]
    fn the_refusal_for_want_of_root_says_to_use_sudo() {
        for status in [Some(VMNET_FAILURE), Some(VMNET_INVALID_ACCESS), Some(VMNET_NOT_AUTHORIZED), None] {
            let e = describe_failure(status, "en0", false);
            assert!(e.contains("com.apple.vm.networking") && e.contains("sudo notvm … --bridge en0"), "{e}");
        }
        // The entitlement's absence is the same refusal for root: a failure there is something else.
        let e = describe_failure(Some(VMNET_FAILURE), "en0", true);
        assert!(!e.contains("sudo notvm") && e.contains("although notvm runs as root"), "{e}");
        // But where vmnet says outright that access is not allowed, the words are the same for either.
        assert!(describe_failure(Some(VMNET_NOT_AUTHORIZED), "en0", true).contains("sudo"));
    }

    #[test]
    fn other_refusals_have_their_own_words_and_the_status() {
        assert!(describe_failure(Some(VMNET_INVALID_ARGUMENT), "utun0", true).contains("status 1003"));
        assert!(describe_failure(Some(VMNET_SHARING_SERVICE_BUSY), "en0", true).contains("busy"));
        assert!(describe_failure(Some(1234), "en0", false).contains("status 1234"));
        assert!(describe_failure(None, "en0", true).contains("no answer"));
    }

    #[test]
    fn the_block_has_the_layout_the_system_expects() {
        // isa, flags and reserved, the function, the descriptor: 32 bytes on 64-bit.
        assert_eq!(size_of::<Block<extern "C" fn()>>(), 32);
        assert_eq!(DESCRIPTOR.size, 32);
        assert_eq!(START_BLOCK.flags & BLOCK_IS_GLOBAL, BLOCK_IS_GLOBAL);
    }

    #[test]
    fn vmnet_loads_with_every_function_that_is_used() {
        assert!(load().is_ok());
    }

    #[test]
    fn without_root_vmnet_refuses_and_the_words_say_what_to_do() {
        // SAFETY: only reads who we are.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let Some(name) = interfaces().into_iter().find(|name| name == "en0") else { return };
        // The request is made for real, and refused: the handler vmnet calls is the block made here.
        match Bridge::start(&name) {
            Err(e) => {
                eprintln!("vmnet said: {e}");
                assert!(e.contains("sudo") && e.contains("status"), "{e}");
            }
            // A build that holds the entitlement is let in; that is not a failure of this.
            Ok(bridge) => drop(bridge),
        }
    }

    #[test]
    fn the_interfaces_listed_leave_out_the_loopback() {
        assert!(!interfaces().iter().any(|name| name == "lo0"));
    }
}
