//! Memory another process hands us, for GPU allocations that must appear in the guest.
//!
//! macOS has no descriptor for memory the GPU allocated. It has Mach memory entries, so the render server (see
//! `patches/virglrenderer`) sends one for each allocation to a service registered here, under a number that it also
//! reports through virglrenderer. Only messages from this process and its children are taken.
use std::collections::HashMap;
use std::ffi::{c_char, c_int, CString};

type Port = u32;
type KernReturn = c_int;

const MESSAGE_ID: c_int = 0x6e76_746d;
const RECEIVE: c_int = 0x2;
const RECEIVE_TIMEOUT: c_int = 0x100;
const WITH_AUDIT_TRAILER: c_int = 3 << 24;
const PROT_READ_WRITE: c_int = 3;
const ANYWHERE: c_int = 1;
const INHERIT_NONE: u32 = 2;
/// Entries received and not yet asked for. One is asked for right after it is sent.
const UNCLAIMED: usize = 16;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Header {
    bits: u32,
    size: u32,
    remote: Port,
    local: Port,
    voucher: Port,
    id: c_int,
}

/// What the render server sends: `struct vkr_apple_message`.
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Message {
    header: Header,
    descriptors: u32,
    entry: Port,
    pad: u32,
    /// Padding, disposition and type, as `mach_msg_port_descriptor_t` packs them.
    kind: u32,
    token: u64,
    size: u64,
}

/// `mach_msg_audit_trailer_t`, which follows the message.
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Trailer {
    kind: u32,
    size: u32,
    sequence: u32,
    sender: [u32; 2],
    audit: [u32; 8],
}

#[repr(C, align(8))]
struct Received {
    message: Message,
    trailer: Trailer,
}

extern "C" {
    static bootstrap_port: Port;
    static mach_task_self_: Port;
    fn bootstrap_check_in(bootstrap: Port, name: *const c_char, port: *mut Port) -> KernReturn;
    fn mach_msg(
        header: *mut Header,
        option: c_int,
        send: u32,
        receive: u32,
        name: Port,
        timeout: u32,
        notify: Port,
    ) -> KernReturn;
    fn mach_msg_destroy(header: *mut Header);
    fn mach_port_deallocate(task: Port, name: Port) -> KernReturn;
    fn mach_port_mod_refs(task: Port, name: Port, right: u32, delta: c_int) -> KernReturn;
    fn mach_vm_map(
        task: Port,
        address: *mut u64,
        size: u64,
        mask: u64,
        flags: c_int,
        object: Port,
        offset: u64,
        copy: c_int,
        current: c_int,
        maximum: c_int,
        inheritance: u32,
    ) -> KernReturn;
    fn mach_vm_deallocate(task: Port, address: u64, size: u64) -> KernReturn;
}

/// Memory shared with whoever allocated it, mapped here until dropped. Stop the guest's access to it first.
pub struct SharedMemory {
    address: u64,
    size: usize,
}

impl SharedMemory {
    pub fn pointer(&self) -> *mut u8 {
        self.address as *mut u8
    }

    pub fn size(&self) -> usize {
        self.size
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        // SAFETY: the mapping `take` made, not used again.
        unsafe { mach_vm_deallocate(mach_task_self_, self.address, self.size as u64) };
    }
}

/// The service memory is sent to.
pub struct MemoryPort {
    port: Port,
    name: String,
    /// Entries by number, with their size.
    entries: HashMap<u64, (Port, u64)>,
}

impl MemoryPort {
    pub fn new() -> Option<MemoryPort> {
        let mut random = [0u8; 8];
        // SAFETY: the buffer is as long as said.
        unsafe { libc::arc4random_buf(random.as_mut_ptr().cast(), random.len()) };
        let name = format!(
            "com.ethandadev.notvm.memory.{}.{:x}",
            std::process::id(),
            u64::from_ne_bytes(random)
        );
        let service = CString::new(name.as_str()).ok()?;
        let mut port = 0;
        // SAFETY: a NUL-terminated name and a place for the port.
        if unsafe { bootstrap_check_in(bootstrap_port, service.as_ptr(), &mut port) } != 0 {
            return None;
        }
        Some(MemoryPort { port, name, entries: HashMap::new() })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Map the memory sent under `token`, if it has arrived.
    pub fn take(&mut self, token: u64) -> Option<SharedMemory> {
        self.receive();
        let (entry, size) = self.entries.remove(&token)?;
        let mut address = 0;
        // SAFETY: a memory entry we hold a right to; the kernel chooses where it goes.
        let mapped = unsafe {
            mach_vm_map(
                mach_task_self_,
                &mut address,
                size,
                0,
                ANYWHERE,
                entry,
                0,
                0,
                PROT_READ_WRITE,
                PROT_READ_WRITE,
                INHERIT_NONE,
            )
        };
        // The mapping keeps the memory alive by itself.
        // SAFETY: our right.
        unsafe { mach_port_deallocate(mach_task_self_, entry) };
        (mapped == 0).then_some(SharedMemory { address, size: size as usize })
    }

    /// Take in every message that is waiting.
    fn receive(&mut self) {
        loop {
            let mut r = Received { message: Message::default(), trailer: Trailer::default() };
            let room = size_of::<Received>() as u32;
            let option = RECEIVE | RECEIVE_TIMEOUT | WITH_AUDIT_TRAILER;
            // SAFETY: the buffer is as large as said.
            if unsafe { mach_msg(&mut r.message.header, option, 0, room, self.port, 0, 0) } != 0 {
                return;
            }
            let m = r.message;
            // The trailer starts where the message ends, which is where we put it only for a message of our size.
            let ours = m.header.id == MESSAGE_ID
                && m.header.size as usize == size_of::<Message>()
                && m.header.bits & 0x8000_0000 != 0
                && m.descriptors == 1
                && trusted(r.trailer.audit[5] as i32);
            if !ours {
                // SAFETY: a message just received, not used again.
                unsafe { mach_msg_destroy(&mut r.message.header) };
                continue;
            }
            if self.entries.len() >= UNCLAIMED {
                for (entry, _) in std::mem::take(&mut self.entries).into_values() {
                    // SAFETY: our rights.
                    unsafe { mach_port_deallocate(mach_task_self_, entry) };
                }
            }
            if let Some((old, _)) = self.entries.insert(m.token, (m.entry, m.size)) {
                // SAFETY: our right.
                unsafe { mach_port_deallocate(mach_task_self_, old) };
            }
        }
    }
}

impl Drop for MemoryPort {
    fn drop(&mut self) {
        // SAFETY: rights this structure holds; -1 receive right (1) takes the service down.
        unsafe {
            for (entry, _) in self.entries.values() {
                mach_port_deallocate(mach_task_self_, *entry);
            }
            mach_port_mod_refs(mach_task_self_, self.port, 1, -1);
        }
    }
}

/// Whether process `pid` is this one or a child of it.
fn trusted(pid: i32) -> bool {
    if pid as u32 == std::process::id() {
        return true;
    }
    // SAFETY: the structure and its size, for the call that fills it.
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = size_of::<libc::proc_bsdinfo>() as c_int;
        let got = libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size);
        got == size && info.pbi_ppid == std::process::id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" {
        fn bootstrap_look_up(bootstrap: Port, name: *const c_char, port: *mut Port) -> KernReturn;
        fn mach_make_memory_entry_64(
            task: Port,
            size: *mut u64,
            offset: u64,
            permission: c_int,
            object: *mut Port,
            parent: Port,
        ) -> KernReturn;
    }

    #[test]
    fn memory_sent_to_the_port_is_shared() {
        let mut port = MemoryPort::new().expect("a bootstrap service");
        let mut here = vec![0u8; 0x8000];
        let start = (here.as_mut_ptr() as usize).next_multiple_of(0x4000) as *mut u8;
        let name = CString::new(port.name()).unwrap();
        // SAFETY: what the render server does, with a page of our own.
        unsafe {
            let (mut to, mut entry, mut size) = (0, 0, 0x4000u64);
            assert_eq!(bootstrap_look_up(bootstrap_port, name.as_ptr(), &mut to), 0);
            const SHARE_READ_WRITE: c_int = 3 | 0x40_0000;
            let made =
                mach_make_memory_entry_64(mach_task_self_, &mut size, start as u64, SHARE_READ_WRITE, &mut entry, 0);
            assert_eq!(made, 0);
            let mut m = Message {
                header: Header { bits: 0x8000_0000 | 19, size: 56, remote: to, id: MESSAGE_ID, ..Header::default() },
                descriptors: 1,
                entry,
                kind: 19 << 16,
                token: 7,
                size,
                ..Message::default()
            };
            assert_eq!(mach_msg(&mut m.header, 0x1 | 0x10, 56, 0, 0, 1000, 0), 0);
            mach_port_deallocate(mach_task_self_, entry);
            mach_port_deallocate(mach_task_self_, to);
        }
        assert!(port.take(8).is_none());
        let shared = port.take(7).expect("the memory");
        assert_eq!(shared.size(), 0x4000);
        // SAFETY: both point at the same page, which outlives these accesses.
        unsafe {
            start.write_volatile(41);
            assert_eq!(shared.pointer().read_volatile(), 41);
            shared.pointer().write_volatile(42);
            assert_eq!(start.read_volatile(), 42);
        }
        assert!(port.take(7).is_none());
    }
}
