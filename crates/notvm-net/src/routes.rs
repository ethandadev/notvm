//! Telling when the Mac's ways out have changed: a VPN went up or down, or it moved to another network. The guest's
//! connections and its name server were made for the old ways, so the caller replugs its cable, and it asks again.
//!
//! The system says on a routing socket that something changed, and says so often (every neighbour it meets adds a
//! route). So each time the table is read, and only what says where traffic goes is compared: routes to networks that
//! were set up, through a router or by hand. Nothing here needs more than an ordinary user.

use std::collections::BTreeSet;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

/// How long the table has to be left alone before it is read: a VPN adds its routes one by one.
const SETTLE: Duration = Duration::from_secs(3);
/// The longest it is waited for, where something never stops talking.
const LONGEST: Duration = Duration::from_secs(10);

/// Flags of `<net/route.h>` that `libc` does not name.
const RTF_BROADCAST: i32 = 0x40_0000;
const RTF_MULTICAST: i32 = 0x80_0000;
const RTF_IFSCOPE: i32 = 0x100_0000;

/// One way out: the family, the network, its mask, the router if there is one, and the interface.
type Route = (u8, [u8; 16], [u8; 16], [u8; 16], u16);
type Table = BTreeSet<Route>;

/// The bytes of the address in the socket address `from`, which may be cut short, as a mask is.
fn address(from: &[u8], family: u8) -> [u8; 16] {
    let (at, length) = if i32::from(family) == libc::AF_INET { (4, 4) } else { (8, 16) };
    let mut out = [0; 16];
    let end = usize::from(from.first().copied().unwrap_or(0)).min(from.len()).min(at + length);
    if end > at {
        out[..end - at].copy_from_slice(&from[at..end]);
    }
    out
}

/// The route one message of a dump tells of, if it is one that says where traffic goes.
fn route(message: &[u8]) -> Option<Route> {
    let header = size_of::<libc::rt_msghdr>();
    if message.len() < header {
        return None;
    }
    // SAFETY: as long as the header, which is numbers only, and read wherever it lies.
    let head = unsafe { std::ptr::read_unaligned(message.as_ptr().cast::<libc::rt_msghdr>()) };
    let flags = head.rtm_flags;
    let passing = libc::RTF_HOST | libc::RTF_WASCLONED | libc::RTF_LLINFO | RTF_BROADCAST | RTF_MULTICAST | RTF_IFSCOPE;
    if flags & libc::RTF_UP == 0 || flags & passing != 0 || flags & (libc::RTF_GATEWAY | libc::RTF_STATIC) == 0 {
        return None;
    }
    // The addresses that follow, in the order of their bits, each to a multiple of four bytes.
    let mut addresses: [&[u8]; 3] = [&[]; 3];
    let mut rest = &message[header..];
    for (bit, slot) in addresses.iter_mut().enumerate() {
        if head.rtm_addrs & (1 << bit) == 0 {
            continue;
        }
        let length = usize::from(*rest.first()?);
        *slot = rest.get(..length)?;
        rest = rest.get(length.max(1).next_multiple_of(4)..).unwrap_or(&[]);
    }
    let [to, gateway, mask] = addresses;
    let family = *to.get(1)?;
    if i32::from(family) != libc::AF_INET && i32::from(family) != libc::AF_INET6 {
        return None;
    }
    let to = address(to, family);
    let local = if i32::from(family) == libc::AF_INET {
        // Loopback, link-local and multicast.
        to[0] == 127 || to[..2] == [169, 254] || to[0] & 0xf0 == 0xe0
    } else {
        to[0] == 0xff || (to[0] == 0xfe && to[1] & 0xc0 == 0x80)
    };
    if local {
        return None;
    }
    let through = match gateway.get(1) {
        Some(&kind) if flags & libc::RTF_GATEWAY != 0 && kind == family => address(gateway, family),
        _ => [0; 16],
    };
    Some((family, to, address(mask, family), through, head.rtm_index))
}

/// The ways out that a dump of the routing table tells of.
fn parse(mut dump: &[u8]) -> Table {
    let mut table = Table::new();
    while let Some(length) = dump.get(..2) {
        let length = usize::from(u16::from_ne_bytes([length[0], length[1]]));
        if length == 0 || length > dump.len() {
            break;
        }
        table.extend(route(&dump[..length]));
        dump = &dump[length..];
    }
    table
}

/// The Mac's routing table as it is now.
fn table() -> io::Result<Table> {
    let mut what = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_DUMP, 0];
    // The table may grow between asking how long it is and reading it.
    for _ in 0..4 {
        let mut length = 0;
        // SAFETY: asks only for the length.
        let asked =
            unsafe { libc::sysctl(what.as_mut_ptr(), 6, std::ptr::null_mut(), &mut length, std::ptr::null_mut(), 0) };
        if asked != 0 {
            break;
        }
        let mut dump = vec![0u8; length + length / 4 + 4096];
        length = dump.len();
        // SAFETY: the buffer is as long as is said.
        let read = unsafe {
            libc::sysctl(what.as_mut_ptr(), 6, dump.as_mut_ptr().cast(), &mut length, std::ptr::null_mut(), 0)
        };
        if read == 0 {
            return Ok(parse(&dump[..length]));
        }
    }
    Err(io::Error::last_os_error())
}

/// Whether there is something to read within `wait`, or ever if there is none; what there is, is read and dropped.
fn heard(socket: &OwnedFd, wait: Option<Duration>) -> io::Result<bool> {
    let mut ready = libc::pollfd { fd: socket.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    let wait = wait.map_or(-1, |d| i32::try_from(d.as_millis()).unwrap_or(i32::MAX));
    // SAFETY: one entry.
    match unsafe { libc::poll(&mut ready, 1, wait) } {
        0 => return Ok(false),
        n if n < 0 => return Err(io::Error::last_os_error()),
        _ => {}
    }
    let mut message = [0u8; 2048];
    // SAFETY: reads into the buffer; the rest of a longer message is dropped by the socket.
    if unsafe { libc::read(socket.as_raw_fd(), message.as_mut_ptr().cast(), message.len()) } <= 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(true)
}

/// Each time `news` returns, read the table, and say `changed` if its ways out are not those of before. Ends when
/// `news` says there will be no more.
fn follow(
    mut before: Table,
    mut news: impl FnMut() -> bool,
    mut now: impl FnMut() -> Option<Table>,
    changed: impl Fn(),
) {
    while news() {
        if let Some(table) = now() {
            if table != before {
                before = table;
                changed();
            }
        }
    }
}

/// Call `changed` whenever the Mac's ways out change, from a thread of its own, for as long as the process runs.
pub fn on_change(changed: impl Fn() + Send + 'static) -> io::Result<()> {
    // SAFETY: makes a socket.
    let fd = unsafe { libc::socket(libc::PF_ROUTE, libc::SOCK_RAW, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a descriptor just made, owned by nothing else.
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    // Read once the socket is there, so that no change falls between.
    let before = table()?;
    let news = move || {
        if heard(&socket, None).is_err() {
            return false;
        }
        let since = Instant::now();
        while since.elapsed() < LONGEST && matches!(heard(&socket, Some(SETTLE)), Ok(true)) {}
        true
    };
    std::thread::Builder::new().name("routes".into()).spawn(move || follow(before, news, || table().ok(), changed))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A message of a dump, as the system lays one out.
    fn message(flags: i32, index: u16, to: [u8; 4], gateway: [u8; 4], prefix: u8) -> Vec<u8> {
        let inet = libc::AF_INET as u8;
        let address = |a: [u8; 4]| [[16, inet, 0, 0], a, [0; 4], [0; 4]].concat();
        let mask = (u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0)).to_be_bytes();
        let mut body = address(to);
        body.extend(address(gateway));
        // A mask is cut short after its last byte that says something.
        let said = usize::from(prefix).div_ceil(8);
        let mut short = vec![0; (4 + said).next_multiple_of(4)];
        if said > 0 {
            short[0] = 4 + said as u8;
            short[4..4 + said].copy_from_slice(&mask[..said]);
        }
        body.extend(short);
        // SAFETY: a header of zeros is a value of the type.
        let mut head: libc::rt_msghdr = unsafe { std::mem::zeroed() };
        head.rtm_msglen = (size_of::<libc::rt_msghdr>() + body.len()) as u16;
        head.rtm_flags = flags;
        head.rtm_index = index;
        head.rtm_addrs = libc::RTA_DST | libc::RTA_GATEWAY | libc::RTA_NETMASK;
        // SAFETY: the header is numbers only, seen as its bytes.
        let bytes = unsafe { std::slice::from_raw_parts((&raw const head).cast::<u8>(), size_of::<libc::rt_msghdr>()) };
        [bytes, &body].concat()
    }

    const UP: i32 = libc::RTF_UP | libc::RTF_STATIC;
    const VIA: i32 = UP | libc::RTF_GATEWAY;

    fn home() -> Vec<u8> {
        message(VIA, 4, [0; 4], [192, 168, 1, 1], 0)
    }

    #[test]
    fn a_vpn_that_goes_up_and_down_is_noticed_and_neighbours_are_not() {
        // A neighbour met, and another interface's own default: neither moves where traffic goes.
        let neighbour = message(
            libc::RTF_UP | libc::RTF_HOST | libc::RTF_WASCLONED | libc::RTF_LLINFO,
            4,
            [192, 168, 1, 20],
            [0; 4],
            32,
        );
        let scoped = message(VIA | RTF_IFSCOPE, 9, [0; 4], [10, 8, 0, 1], 0);
        let noisy = [home(), neighbour, scoped].concat();
        // A VPN that takes everything, in the two halves that hide the default without removing it.
        let vpn = [home(), message(UP, 12, [0; 4], [0; 4], 1), message(UP, 12, [128, 0, 0, 0], [0; 4], 1)].concat();
        let steps = [noisy, vpn.clone(), vpn, home()];
        let step = Cell::new(0);
        let changes = Cell::new(0);
        let seen = std::cell::RefCell::new(Vec::new());
        follow(
            parse(&home()),
            || {
                step.set(step.get() + 1);
                step.get() <= steps.len()
            },
            || Some(parse(&steps[step.get() - 1])),
            || {
                changes.set(changes.get() + 1);
                seen.borrow_mut().push(step.get());
            },
        );
        assert_eq!((changes.get(), seen.take()), (2, vec![2, 4]));
    }

    #[test]
    fn another_router_and_no_network_at_all_are_changes() {
        let other = message(VIA, 4, [0; 4], [10, 0, 0, 1], 0);
        assert_ne!(parse(&home()), parse(&other));
        assert_eq!(parse(&home()).len(), 1);
        assert!(parse(&[]).is_empty());
        // Cut off or made up, a dump is read no further than it holds.
        let cut = home();
        for length in 0..cut.len() {
            assert!(parse(&cut[..length]).is_empty());
        }
    }

    #[test]
    fn the_macs_own_table_is_read() {
        table().unwrap();
        on_change(|| {}).unwrap();
    }
}
