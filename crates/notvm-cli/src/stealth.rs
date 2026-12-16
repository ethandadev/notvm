//! `--stealth`: leave out or change what tells a guest that it is not on a machine of its own.
//!
//! The defaults are kept as they are, as machines and their saved states were made with them.
use notvm_core::smbios::Draw;
use notvm_net::nat::Lan;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

fn random() -> u64 {
    let mut bytes = [0u8; 8];
    // SAFETY: room for as much as is asked for.
    unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), bytes.len()) };
    u64::from_le_bytes(bytes)
}

/// What the machine on `disk` draws its serial numbers and addresses from: made once, and kept beside the disk, so
/// that the guest finds the same machine each time. Without a disk to keep it by, a new one each time.
pub fn seed(disk: Option<&Path>) -> io::Result<u64> {
    let Some(disk) = disk.filter(|d| d.is_file()) else { return Ok(random()) };
    let mut name = disk.as_os_str().to_owned();
    name.push(".identity");
    match File::options().write(true).create_new(true).open(&name) {
        Ok(mut file) => {
            let seed = random();
            writeln!(file, "{seed:016x}")?;
            Ok(seed)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let text = fs::read_to_string(&name)?;
            u64::from_str_radix(text.trim(), 16)
                .map_err(|_| io::Error::other(format!("{} is damaged", Path::new(&name).display())))
        }
        Err(e) => Err(e),
    }
}

/// Give the machine on `disk` another identity, if it has one of its own: a copy that boots afresh is not to say it
/// is the machine it was copied from.
pub fn renew(disk: &Path) -> io::Result<()> {
    let mut name = disk.as_os_str().to_owned();
    name.push(".identity");
    match File::options().write(true).truncate(true).open(&name) {
        Ok(mut file) => writeln!(file, "{:016x}", random()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// A home network of this machine's own: a router's address, its maker, the address it gave out, and its IPv6
/// network's global ID.
pub fn lan(seed: u64) -> Lan {
    let mut draw = Draw(!seed);
    let [a, b, c, subnet, host, ..] = draw.next().to_le_bytes();
    let [g0, g1, g2, g3, g4, ..] = draw.next().to_le_bytes();
    // TP-Link's. The third number stays clear of those that real routers come set to.
    Lan::private([0x50, 0xc7, 0xbf, a, b, c], 80 + subnet % 100, 20 + host % 200, [g0, g1, g2, g3, g4])
}

/// The option `--stealth` still refuses, if any: each is a virtio device that a guest sees is virtual. `--gpu` is not
/// among them. The person who asks for both has said the display adapter may show, and 3D needs it to be one.
pub fn refused(share: bool, balloon: bool) -> Option<&'static str> {
    [("--share", share), ("--balloon", balloon)].into_iter().find(|&(_, asked)| asked).map(|(flag, _)| flag)
}

/// What `--stealth --gpu` says at start, so nobody takes the machine for fully hidden: the one device that cannot be
/// disguised, and what a guest sees of it.
pub const GPU_NOTICE: &str = "notvm: --stealth with --gpu: the guest sees a virtio-gpu display adapter \
    (PCI 1af4:1050, as every virtio-gpu is). Everything else stays hidden";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stealth_refuses_the_virtio_devices_it_can_leave_out_but_not_the_gpu() {
        assert_eq!(refused(false, false), None);
        assert_eq!(refused(true, false), Some("--share"));
        assert_eq!(refused(false, true), Some("--balloon"));
        assert_eq!(refused(true, true), Some("--share"));
        assert!(GPU_NOTICE.contains("virtio-gpu") && !GPU_NOTICE.contains('\n'));
    }

    #[test]
    fn a_disk_keeps_its_identity() {
        let dir = std::env::temp_dir().join(format!("notvm-stealth-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        fs::write(&disk, "a disk").unwrap();
        let first = seed(Some(&disk)).unwrap();
        assert_eq!(seed(Some(&disk)).unwrap(), first);
        assert_eq!(lan(first), lan(first));
        assert_ne!(lan(first), lan(first ^ 1));
        // Over IPv6 too: a unique local network of its own, not the usual fd00:a::/64.
        let (router6, other) = (lan(first).router6, lan(first ^ 1).router6);
        assert_ne!(router6.segments()[..4], other.segments()[..4]);
        assert_eq!(router6.octets()[0], 0xfd);
        assert_ne!(router6.segments()[..4], notvm_net::nat::PREFIX6.segments()[..4]);
        assert_ne!(seed(None).unwrap(), seed(None).unwrap());
        fs::write(dir.join("disk.img.identity"), "not a number").unwrap();
        assert!(seed(Some(&disk)).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
