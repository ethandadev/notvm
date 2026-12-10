//! A linear framebuffer in its own guest-physical window, like the VRAM aperture of a real graphics adapter.
//!
//! The guest sees plain pixels (32-bit little-endian `x8r8g8b8`): the firmware exposes them as UEFI graphics output
//! and Linux drives them with `simpledrm`/`efifb`, so no guest driver is needed.

use crate::mem::GuestRam;

/// Guest-physical address of the first pixel. Outside RAM, so no memory map has to reserve it.
pub const FB_BASE: u64 = 0x7_0000_0000;
/// Mapping granularity: the window is rounded up to this.
const FB_ALIGN: usize = 2 << 20;

pub struct Framebuffer {
    pub mem: GuestRam,
    pub width: u32,
    pub height: u32,
}

impl Framebuffer {
    pub fn new(width: u32, height: u32) -> Framebuffer {
        let size = (width as usize * height as usize * 4).next_multiple_of(FB_ALIGN);
        Framebuffer { mem: GuestRam::new(FB_BASE, size), width, height }
    }

    /// Bytes per row.
    pub fn stride(&self) -> u32 {
        self.width * 4
    }

    pub fn pixel_count(&self) -> usize {
        self.width as usize * self.height as usize
    }

    /// Copy the current picture, one `0x00RRGGBB` word per pixel, row by row.
    pub fn read_pixels(&self, out: &mut [u32]) {
        assert_eq!(out.len(), self.pixel_count());
        // SAFETY: any byte pattern is a valid u32, and the slice covers exactly the same bytes.
        let bytes = unsafe { std::slice::from_raw_parts_mut(out.as_mut_ptr() as *mut u8, out.len() * 4) };
        self.mem.read(FB_BASE, bytes);
    }

    /// The current picture as a PNG file (uncompressed, which keeps this free of dependencies).
    pub fn to_png(&self) -> Vec<u8> {
        let mut pixels = vec![0u32; self.pixel_count()];
        self.read_pixels(&mut pixels);
        png(self.width, self.height, &pixels)
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, e) in table.iter_mut().enumerate() {
        *e = (0..8).fold(n as u32, |c, _| if c & 1 == 1 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 });
    }
    !data.iter().fold(!0u32, |c, b| table[((c ^ *b as u32) & 0xff) as usize] ^ (c >> 8))
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 is the longest run that cannot overflow before reducing.
    for chunk in data.chunks(5552) {
        for byte in chunk {
            a += *byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn png(width: u32, height: u32, pixels: &[u32]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(height as usize * (1 + 3 * width as usize));
    for row in pixels.chunks(width as usize) {
        raw.push(0); // no filter
        for p in row {
            raw.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
    }
    // A zlib stream of "stored" deflate blocks.
    let mut z = vec![0x78, 0x01];
    let blocks = raw.chunks(0xffff).count();
    for (i, block) in raw.chunks(0xffff).enumerate() {
        z.push((i + 1 == blocks) as u8);
        z.extend_from_slice(&(block.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = [width.to_be_bytes(), height.to_be_bytes()].concat();
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_match_known_values() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    }

    #[test]
    fn png_holds_the_guest_pixels() {
        let fb = Framebuffer::new(2, 1);
        fb.mem.write(FB_BASE, &[0x33, 0x22, 0x11, 0x00, 0xff, 0x00, 0x00, 0x00]); // x8r8g8b8, little endian
        let p = fb.to_png();
        assert_eq!(&p[1..4], b"PNG");
        let raw = [0u8, 0x11, 0x22, 0x33, 0x00, 0x00, 0xff];
        assert!(p.windows(raw.len()).any(|w| w == raw));
    }
}
