//! Records the guest's Ethernet frames in the classic pcap format, which Wireshark and tcpdump read.
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const MAGIC: [u8; 4] = 0xa1b2_c3d4u32.to_le_bytes();
const SNAPLEN: u32 = 256 << 10;
const ETHERNET: u32 = 1;

pub struct Pcap(File);

impl Pcap {
    /// Start a capture at `path`, or carry on one that is there, as after the guest reboots. A file that is not a
    /// capture of ours is left alone.
    pub fn open(path: &Path) -> io::Result<Pcap> {
        let mut file = File::options().read(true).append(true).create(true).open(path)?;
        if file.metadata()?.len() == 0 {
            let mut header = MAGIC.to_vec();
            header.extend_from_slice(&2u16.to_le_bytes()); // version 2.4
            header.extend_from_slice(&4u16.to_le_bytes());
            header.extend_from_slice(&[0; 8]); // time zone, accuracy
            header.extend_from_slice(&SNAPLEN.to_le_bytes());
            header.extend_from_slice(&ETHERNET.to_le_bytes());
            file.write_all(&header)?;
        } else {
            let mut magic = [0; 4];
            file.read_exact(&mut magic)?;
            if magic != MAGIC {
                return Err(io::Error::other("the file exists and is not a packet capture"));
            }
        }
        Ok(Pcap(file))
    }

    /// Add one frame. Written at once, so that nothing is lost when the VM stops.
    pub fn record(&mut self, frame: &[u8]) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let kept = frame.len().min(SNAPLEN as usize);
        let mut record = Vec::with_capacity(16 + kept);
        for word in [now.as_secs() as u32, now.subsec_micros(), kept as u32, frame.len() as u32] {
            record.extend_from_slice(&word.to_le_bytes());
        }
        record.extend_from_slice(&frame[..kept]);
        let _ = self.0.write_all(&record);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_capture_and_only_carries_on_a_capture() {
        let path = std::env::temp_dir().join(format!("notvm-pcap-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        Pcap::open(&path).unwrap().record(&[1, 2, 3]);
        Pcap::open(&path).unwrap().record(&[4]);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes.len(), 24 + (16 + 3) + (16 + 1));
        assert_eq!(&bytes[..4], &MAGIC);
        assert_eq!(&bytes[24 + 8..24 + 19], &[3, 0, 0, 0, 3, 0, 0, 0, 1, 2, 3]);
        std::fs::write(&path, b"my notes").unwrap();
        assert!(Pcap::open(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"my notes");
        std::fs::remove_file(&path).unwrap();
    }
}
