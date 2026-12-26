//! Frames from the guest into the network translator: Ethernet, ARP, IPv4, ICMP, UDP, DHCP, TCP.
//!
//! Only frames the translator answers by itself are passed on, rewritten as the unit tests do it, so that nothing
//! leaves the machine: IPv4 goes to the gateway (or, on a network of the guest's own, runs out of time to live on
//! the way elsewhere), UDP only to the DHCP server, and TCP never opens a connection.
#![no_main]

use libfuzzer_sys::fuzz_target;
use notvm_net::nat::{Lan, Nat, GW_IP};
use std::sync::mpsc::sync_channel;

const ETH_IPV4: [u8; 2] = [0x08, 0x00];
const TCP: u8 = 6;
const UDP: u8 = 17;
const SYN: u8 = 0x02;

/// Make `frame` one that is answered without going anywhere.
fn local_only(frame: &mut Vec<u8>, gateway: [u8; 4], far: bool) {
    if frame.len() < 34 || frame[12..14] != ETH_IPV4 {
        return;
    }
    if far {
        // Somewhere on the internet, with too little time to live to get there.
        frame[30] = 8;
        frame[22] &= 1;
        return;
    }
    frame[30..34].copy_from_slice(&gateway);
    let l4 = 14 + usize::from(frame[14] & 15) * 4;
    match frame[23] {
        UDP if frame.len() >= l4 + 4 => frame[l4 + 2..l4 + 4].copy_from_slice(&67u16.to_be_bytes()),
        UDP => frame.truncate(14),
        TCP if frame.len() > l4 + 13 => frame[l4 + 13] &= !SYN,
        // An echo request to the gateway is answered by the translator itself.
        _ => {}
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&how, frames)) = data.split_first() else { return };
    let (tx, rx) = sync_channel(64);
    let nat = Nat::new(tx, [2; 6]);
    let own = how & 1 != 0;
    let gateway = if own {
        let lan = Lan::private([0x50, 0xc7, 0xbf, 1, 2, 3], 137, 23, [1, 2, 3, 4, 5]);
        nat.set_lan(lan);
        lan.gateway
    } else {
        GW_IP
    };
    // Several frames, each after a two-byte length, so that what one leaves behind meets the next.
    let mut rest = frames;
    while let [a, b, tail @ ..] = rest {
        let n = usize::from(u16::from_le_bytes([*a, *b])).min(tail.len());
        let (frame, after) = tail.split_at(n);
        rest = after;
        let mut frame = frame.to_vec();
        local_only(&mut frame, gateway.octets(), own && how & 2 != 0);
        nat.handle_now(&frame);
        while rx.try_recv().is_ok() {}
    }
});
