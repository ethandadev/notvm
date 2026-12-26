//! The network adapter and what it can reach.

use super::{refuse, Args};

/// Take `k` if it is one of this group's options, reading its value with `val`.
pub(super) fn take(a: &mut Args, k: &str, val: &mut dyn FnMut() -> String) -> bool {
    match k {
        "--no-net" => a.net = false,
        "--nic" => match val().as_str() {
            "intel" => (a.usb_nic, a.virtio_nic) = (false, false),
            "usb" => (a.usb_nic, a.virtio_nic) = (true, false),
            "virtio" => (a.usb_nic, a.virtio_nic) = (false, true),
            _ => refuse(k),
        },
        "--forward" => a.forwards.push(parse_forward(&val()).unwrap_or_else(|| refuse(k))),
        "--host-port" => a.host_ports.push(val().parse().ok().filter(|&p| p != 0).unwrap_or_else(|| refuse(k))),
        "--host-only" => a.host_only = true,
        "--vm-network" => a.vm_network = Some(val()),
        "--bridge" => a.bridge = Some(val()),
        "--net-down" => a.net_down = Some(val().parse().unwrap_or_else(|_| refuse(k))),
        "--net-up" => a.net_up = Some(val().parse().unwrap_or_else(|_| refuse(k))),
        "--pcap" => a.pcap = Some(val()),
        "--mac" => {
            let parts: Vec<u8> = val().split(':').filter_map(|h| u8::from_str_radix(h, 16).ok()).collect();
            a.profile.nic_mac = parts.try_into().unwrap_or_else(|_| refuse(k));
        }
        _ => return false,
    }
    true
}

pub(super) fn parse_forward(s: &str) -> Option<(u16, u16)> {
    let (host, guest) = s.split_once(':')?;
    Some((host.parse().ok().filter(|&p| p != 0)?, guest.parse().ok().filter(|&p| p != 0)?))
}

/// Whether `--bridge` can go with the rest of what is asked for. The guest on the Mac's own network has its own address
/// there and meets the real router, so what the NAT is for (its gateway, its ports, its made-up router) has no place.
pub(super) fn check_bridge(a: &Args) -> Result<(), String> {
    let Some(interface) = &a.bridge else { return Ok(()) };
    notvm_net::bridge::validate_name(interface).map_err(|e| format!("--bridge: {e}"))?;
    let gateway = "it is served at the NAT's gateway address, which a bridged guest does not have";
    let refused: [(bool, &str, String); 10] = [
        (!a.net, "--no-net", "--bridge is a network, which --no-net leaves out".into()),
        (a.vm_network.is_some(), "--vm-network", "both are a network in place of the usual one".into()),
        (a.host_only, "--host-only", "a bridged guest is on your network, with everything beyond it".into()),
        (
            !a.forwards.is_empty(),
            "--forward",
            "a bridged guest has an address of its own on your network: connect to that, there is no NAT to forward from".into(),
        ),
        (!a.host_ports.is_empty(), "--host-port", "it opens the Mac's ports at the NAT's gateway address, which a bridged guest does not have".into()),
        (a.web_share.is_some(), "--web-share", gateway.into()),
        (a.helper, "--helper", gateway.into()),
        (a.printing, "--printing", gateway.into()),
        (a.block_ntp, "--block-ntp", "a bridged guest's traffic does not pass the NAT that drops it".into()),
        (
            a.stealth.is_some(),
            "--stealth",
            "its network is a router and a LAN made up by the NAT, and a bridged guest meets the real ones".into(),
        ),
    ];
    match refused.into_iter().find(|(given, ..)| *given) {
        Some((_, option, why)) => Err(format!("--bridge cannot go with {option}: {why}")),
        None => Ok(()),
    }
}

/// The last half of a network address made from `of` (FNV-1a).
pub(super) fn address_of(of: &str) -> [u8; 3] {
    let hash = of.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let [.., a, b, c] = hash.to_be_bytes();
    [a, b, c]
}
