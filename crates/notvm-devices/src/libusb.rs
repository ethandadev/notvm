//! USB devices of the Mac, through libusb, to be plugged into the guest's controller.
//!
//! The library is loaded at run time, so notvm builds and runs without it (`brew install libusb`). A device that macOS
//! has a driver for (drives, keyboards, serial adapters) is only to be had as root, after ejecting it.
use crate::xhci::host::{HostDevice, Outcome, Speed};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

const LIBRARY: &CStr = c"/opt/homebrew/opt/libusb/lib/libusb-1.0.0.dylib";

type Context = *mut c_void;
type Device = *mut c_void;
type Handle = *mut c_void;

const ERROR_ACCESS: c_int = -3;
const ERROR_PIPE: c_int = -9;
const CLASS_HUB: u8 = 9;
const STATUS_COMPLETED: c_int = 0;
const STATUS_CANCELLED: c_int = 3;
const STATUS_STALL: c_int = 4;
const BULK: u8 = 2;
const INTERRUPT: u8 = 3;

/// `struct libusb_device_descriptor`.
#[repr(C)]
#[derive(Default)]
struct Descriptor {
    length: u8,
    kind: u8,
    usb: u16,
    class: u8,
    subclass: u8,
    protocol: u8,
    packet0: u8,
    vendor: u16,
    product: u16,
    release: u16,
    manufacturer_string: u8,
    product_string: u8,
    serial_string: u8,
    configurations: u8,
}

/// `struct libusb_transfer`, without the isochronous packets that follow it.
#[repr(C)]
struct Transfer {
    handle: Handle,
    flags: u8,
    endpoint: u8,
    kind: u8,
    timeout: c_uint,
    status: c_int,
    length: c_int,
    actual_length: c_int,
    callback: extern "C" fn(*mut Transfer),
    user_data: *mut c_void,
    buffer: *mut u8,
    iso_packets: c_int,
}

macro_rules! library {
    ($($name:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Functions { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }
        impl Functions {
            fn load(lib: *mut c_void) -> Option<Functions> {
                Some(Functions { $($name: {
                    let symbol = concat!("libusb_", stringify!($name), "\0");
                    // SAFETY: a symbol of this name in libusb has this signature.
                    unsafe {
                        let p = libc::dlsym(lib, symbol.as_ptr() as *const c_char);
                        if p.is_null() { return None; }
                        std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(p)
                    }
                },)* })
            }
        }
    };
}

library! {
    init: fn(*mut Context) -> c_int;
    get_device_list: fn(Context, *mut *mut Device) -> isize;
    free_device_list: fn(*mut Device, c_int);
    get_device_descriptor: fn(Device, *mut Descriptor) -> c_int;
    get_device_speed: fn(Device) -> c_int;
    open: fn(Device, *mut Handle) -> c_int;
    close: fn(Handle);
    get_string_descriptor_ascii: fn(Handle, u8, *mut u8, c_int) -> c_int;
    set_auto_detach_kernel_driver: fn(Handle, c_int) -> c_int;
    get_configuration: fn(Handle, *mut c_int) -> c_int;
    set_configuration: fn(Handle, c_int) -> c_int;
    claim_interface: fn(Handle, c_int) -> c_int;
    release_interface: fn(Handle, c_int) -> c_int;
    set_interface_alt_setting: fn(Handle, c_int, c_int) -> c_int;
    clear_halt: fn(Handle, u8) -> c_int;
    control_transfer: fn(Handle, u8, u8, u16, u16, *mut u8, u16, c_uint) -> c_int;
    alloc_transfer: fn(c_int) -> *mut Transfer;
    free_transfer: fn(*mut Transfer);
    submit_transfer: fn(*mut Transfer) -> c_int;
    cancel_transfer: fn(*mut Transfer) -> c_int;
    handle_events: fn(Context) -> c_int;
}

struct Library {
    f: Functions,
    context: Context,
}

// SAFETY: libusb contexts may be used from any thread.
unsafe impl Send for Library {}
// SAFETY: as above.
unsafe impl Sync for Library {}

/// The library, loaded and with a thread delivering its events.
fn library() -> Result<&'static Library, String> {
    static LOADED: OnceLock<Result<Library, String>> = OnceLock::new();
    let loaded = LOADED.get_or_init(|| {
        // SAFETY: a constant, null-terminated path.
        let lib = unsafe { libc::dlopen(LIBRARY.as_ptr(), libc::RTLD_NOW) };
        let f =
            (!lib.is_null()).then(|| Functions::load(lib)).flatten().ok_or("libusb is missing: brew install libusb")?;
        let mut context = std::ptr::null_mut();
        // SAFETY: room for one context pointer.
        if unsafe { (f.init)(&mut context) } != 0 {
            return Err("cannot start libusb".to_string());
        }
        Ok(Library { f, context })
    });
    let library = loaded.as_ref().map_err(String::clone)?;
    static EVENTS: OnceLock<()> = OnceLock::new();
    EVENTS.get_or_init(|| {
        std::thread::spawn(move || loop {
            // SAFETY: the context lives as long as the process.
            unsafe { (library.f.handle_events)(library.context) };
        });
    });
    Ok(library)
}

/// `1234:abcd`, as `--usb` takes it.
pub fn parse_id(text: &str) -> Option<(u16, u16)> {
    let (vendor, product) = text.split_once(':')?;
    Some((u16::from_str_radix(vendor, 16).ok()?, u16::from_str_radix(product, 16).ok()?))
}

fn speed(code: c_int) -> Speed {
    match code {
        1 => Speed::Low,
        2 => Speed::Full,
        4 | 5 => Speed::Super,
        _ => Speed::High,
    }
}

/// Call `each` on every device that is not a hub, until it returns something.
fn find<T>(lib: &Library, mut each: impl FnMut(Device, &Descriptor) -> Option<T>) -> Option<T> {
    let mut list = std::ptr::null_mut();
    // SAFETY: the list is freed below, and its devices are only used before that.
    unsafe {
        let count = (lib.f.get_device_list)(lib.context, &mut list);
        if count < 0 {
            return None;
        }
        let found = std::slice::from_raw_parts(list, count as usize).iter().find_map(|&device| {
            let mut descriptor = Descriptor::default();
            ((lib.f.get_device_descriptor)(device, &mut descriptor) == 0 && descriptor.class != CLASS_HUB)
                .then(|| each(device, &descriptor))
                .flatten()
        });
        (lib.f.free_device_list)(list, 1);
        found
    }
}

/// One line for each device that can be asked for: its ID, speed and name.
pub fn list() -> Result<Vec<String>, String> {
    let lib = library()?;
    let mut lines = Vec::new();
    find(lib, |device, d| {
        let mut name = String::new();
        let mut handle = std::ptr::null_mut();
        // SAFETY: a device from the current list; the handle is closed here.
        unsafe {
            if (lib.f.open)(device, &mut handle) == 0 {
                for index in [d.manufacturer_string, d.product_string] {
                    let mut text = [0u8; 128];
                    let n = if index == 0 {
                        0
                    } else {
                        (lib.f.get_string_descriptor_ascii)(handle, index, text.as_mut_ptr(), text.len() as c_int)
                    };
                    if n > 0 {
                        name.push(' ');
                        name.push_str(&String::from_utf8_lossy(&text[..n as usize]));
                    }
                }
                (lib.f.close)(handle);
            }
        }
        // SAFETY: as above.
        let speed = speed(unsafe { (lib.f.get_device_speed)(device) });
        lines.push(format!("{:04x}:{:04x}  {speed:?} speed {name}", d.vendor, d.product));
        None::<()>
    });
    Ok(lines)
}

pub struct UsbDevice {
    lib: &'static Library,
    handle: Handle,
    speed: Speed,
}

// SAFETY: libusb handles may be used from several threads at once.
unsafe impl Send for UsbDevice {}
// SAFETY: as above.
unsafe impl Sync for UsbDevice {}

impl UsbDevice {
    /// Take the first device with this ID away from the Mac.
    pub fn open(vendor: u16, product: u16) -> Result<UsbDevice, String> {
        let lib = library()?;
        let id = format!("{vendor:04x}:{product:04x}");
        let opened = find(lib, |device, d| {
            ((d.vendor, d.product) == (vendor, product)).then(|| {
                let mut handle = std::ptr::null_mut();
                // SAFETY: a device from the current list.
                let result = unsafe { (lib.f.open)(device, &mut handle) };
                // SAFETY: as above.
                (result, handle, speed(unsafe { (lib.f.get_device_speed)(device) }))
            })
        });
        let (result, handle, speed) = opened.ok_or(format!("no USB device {id}; see --usb list"))?;
        if result != 0 {
            return Err(format!("cannot open USB device {id} (libusb error {result})"));
        }
        let device = UsbDevice { lib, handle, speed };
        // SAFETY: an open handle.
        unsafe {
            (lib.f.set_auto_detach_kernel_driver)(handle, 1);
            let mut configuration = 0;
            if (lib.f.get_configuration)(handle, &mut configuration) == 0 && configuration == 0 {
                (lib.f.set_configuration)(handle, 1);
            }
        }
        match device.claim() {
            Ok(()) => Ok(device),
            Err(ERROR_ACCESS) => Err(format!(
                "macOS is using USB device {id}. Eject it first and run notvm with sudo, or choose another device"
            )),
            Err(e) => Err(format!("cannot claim USB device {id} (libusb error {e})")),
        }
    }

    /// How many interfaces the current configuration has.
    fn interfaces(&self) -> c_int {
        let mut header = [0u8; 9];
        let mut configuration = 0;
        // SAFETY: an open handle, and a buffer of the length given.
        unsafe {
            (self.lib.f.get_configuration)(self.handle, &mut configuration);
            // GET_DESCRIPTOR of configurations by index, until the current one.
            for index in 0..8 {
                let n = (self.lib.f.control_transfer)(
                    self.handle,
                    0x80,
                    6,
                    0x0200 | index,
                    0,
                    header.as_mut_ptr(),
                    9,
                    1000,
                );
                if n < 9 {
                    break;
                }
                if c_int::from(header[5]) == configuration {
                    return header[4].into();
                }
            }
        }
        1
    }

    fn claim(&self) -> Result<(), c_int> {
        for interface in 0..self.interfaces() {
            // SAFETY: an open handle.
            let result = unsafe { (self.lib.f.claim_interface)(self.handle, interface) };
            if result != 0 {
                return Err(result);
            }
        }
        Ok(())
    }

    fn configure(&self, wanted: c_int) -> c_int {
        let mut current = 0;
        // SAFETY: an open handle.
        unsafe {
            (self.lib.f.get_configuration)(self.handle, &mut current);
            if current != wanted {
                for interface in 0..self.interfaces() {
                    (self.lib.f.release_interface)(self.handle, interface);
                }
                let result = (self.lib.f.set_configuration)(self.handle, wanted);
                if result != 0 {
                    return result;
                }
            }
        }
        self.claim().map_or_else(|e| e, |()| 0)
    }
}

fn outcome(result: c_int) -> Outcome {
    match result {
        n if n >= 0 => Outcome::Done(n as usize),
        ERROR_PIPE => Outcome::Stall,
        _ => Outcome::Failed,
    }
}

/// Where the event thread says a transfer is over.
#[derive(Default)]
struct Over {
    done: Mutex<bool>,
    changed: Condvar,
}

extern "C" fn completed(transfer: *mut Transfer) {
    // SAFETY: `user_data` is the `Arc` given to this transfer, taken back exactly once.
    let over = unsafe { Arc::from_raw((*transfer).user_data as *const Over) };
    *over.done.lock().unwrap() = true;
    over.changed.notify_all();
}

impl HostDevice for UsbDevice {
    fn speed(&self) -> Speed {
        self.speed
    }

    fn control(&self, setup: [u8; 8], data: &mut [u8]) -> Outcome {
        let [kind, request, v0, v1, i0, i1, ..] = setup;
        let (value, index) = (u16::from_le_bytes([v0, v1]), u16::from_le_bytes([i0, i1]));
        // SAFETY: an open handle, and a buffer of the length given.
        unsafe {
            match (kind, request, value) {
                // These change what libusb itself keeps track of, so they have calls of their own.
                (0x00, 0x09, _) => outcome(self.configure(value.into()).min(0)),
                (0x01, 0x0b, _) => {
                    outcome((self.lib.f.set_interface_alt_setting)(self.handle, index.into(), value.into()))
                }
                (0x02, 0x01, 0) => outcome((self.lib.f.clear_halt)(self.handle, index as u8)),
                _ => {
                    let length = data.len() as u16;
                    outcome((self.lib.f.control_transfer)(
                        self.handle,
                        kind,
                        request,
                        value,
                        index,
                        data.as_mut_ptr(),
                        length,
                        5000,
                    ))
                }
            }
        }
    }

    fn transfer(&self, endpoint: u8, interrupt: bool, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
        // SAFETY: allocates a transfer without isochronous packets.
        let transfer = unsafe { (self.lib.f.alloc_transfer)(0) };
        if transfer.is_null() {
            return Outcome::Failed;
        }
        let over = Arc::new(Over::default());
        let theirs = Arc::into_raw(over.clone());
        // SAFETY: the transfer and `data` stay until the callback has run, which is waited for below.
        let (status, moved) = unsafe {
            (*transfer).handle = self.handle;
            (*transfer).endpoint = endpoint;
            (*transfer).kind = if interrupt { INTERRUPT } else { BULK };
            (*transfer).timeout = 0;
            (*transfer).length = data.len() as c_int;
            (*transfer).buffer = data.as_mut_ptr();
            (*transfer).callback = completed;
            (*transfer).user_data = theirs as *mut c_void;
            if (self.lib.f.submit_transfer)(transfer) != 0 {
                drop(Arc::from_raw(theirs));
                (self.lib.f.free_transfer)(transfer);
                return Outcome::Failed;
            }
            let mut done = over.done.lock().unwrap();
            let mut asked = false;
            while !*done {
                done = over.changed.wait_timeout(done, Duration::from_millis(20)).unwrap().0;
                if !*done && !asked && cancelled() {
                    (self.lib.f.cancel_transfer)(transfer);
                    asked = true;
                }
            }
            let result = ((*transfer).status, (*transfer).actual_length);
            (self.lib.f.free_transfer)(transfer);
            result
        };
        match status {
            STATUS_COMPLETED | STATUS_CANCELLED => Outcome::Done(moved.max(0) as usize),
            STATUS_STALL => Outcome::Stall,
            _ => Outcome::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_id() {
        assert_eq!(parse_id("0781:55ab"), Some((0x0781, 0x55ab)));
        assert_eq!(parse_id("0781"), None);
        assert_eq!(parse_id("list:x"), None);
    }
}
