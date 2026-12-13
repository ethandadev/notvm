//! The EDID of the monitor the display adapter says it drives. It is how the guest learns the refresh rate it may
//! draw at.

use std::sync::atomic::{AtomicU32, Ordering};

/// The dots per inch the monitor says it has. Systems choose how much to enlarge what they draw from it, so a Mac with
/// a Retina display should say about twice the usual.
static DENSITY: AtomicU32 = AtomicU32::new(110);

/// Say that the monitor has this many dots per inch, from now on.
pub fn set_density(dpi: u32) {
    DENSITY.store(dpi.clamp(72, 400), Ordering::Relaxed);
}

/// The longest pixel clock a timing descriptor can state, in units of 10 kHz.
const MAX_CLOCK: u64 = 0xffff;
const HBLANK: u32 = 160;
const HFRONT: u32 = 48;
const HSYNC: u32 = 32;
const VFRONT: u32 = 3;
const VSYNC: u32 = 6;

/// The pixel clock, in units of 10 kHz, and the vertical blanking of a mode with reduced blanking.
fn timing(width: u32, height: u32, refresh: u32) -> (u64, u32) {
    // At least 460 µs of vertical blanking, as CVT reduced blanking asks.
    let busy = u64::from(refresh) * 460;
    let vblank = (u64::from(height) * busy / (1_000_000 - busy) + 1).max(u64::from(VFRONT + VSYNC + 6)) as u32;
    let clock = u64::from(width + HBLANK) * u64::from(height + vblank) * u64::from(refresh) / 10_000;
    (clock, vblank)
}

/// A monitor of `width`×`height` at `refresh` Hz. That is one block of 128 bytes where its timing fields can say it,
/// and otherwise a second, DisplayID block: the fields end at 4095 pixels and 655 MHz, and a 5K display, or a 4K one
/// at 120 Hz, is past that. `None` if the size cannot be described either way.
pub fn edid(width: u32, height: u32, refresh: u32) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return None;
    }
    let fits = width <= 4095 && height <= 4095 && timing(width, height, refresh).0 <= MAX_CLOCK;
    if fits {
        return Some(base(width, height, refresh, false)?.to_vec());
    }
    // The first block then holds a mode a quarter of the size, for whatever does not read the second.
    let first = base((width / 2).min(4088), (height / 2).min(4088), 60, true)?;
    Some([first, extension(width, height, refresh)].concat())
}

/// The DisplayID block with the one mode, marked as the preferred one.
fn extension(width: u32, height: u32, refresh: u32) -> [u8; 128] {
    let (clock, vblank) = timing(width, height, refresh);
    let mut e = [0u8; 128];
    // Tag, version 1.3, bytes of data blocks, a desktop monitor, no further blocks.
    e[..5].copy_from_slice(&[0x70, 0x13, 23, 3, 0]);
    // A block of detailed timings, holding one.
    e[5..8].copy_from_slice(&[3, 0, 20]);
    let t = &mut e[8..28];
    t[..3].copy_from_slice(&((clock - 1) as u32).to_le_bytes()[..3]);
    t[3] = 0x80; // preferred
    let less_one = [width, HBLANK, HFRONT, HSYNC, height, vblank, VFRONT, VSYNC];
    for (field, value) in t[4..].as_chunks_mut::<2>().0.iter_mut().zip(less_one) {
        *field = ((value - 1) as u16).to_le_bytes();
    }
    e[28] = 0u8.wrapping_sub(e[1..28].iter().fold(0u8, |sum, &b| sum.wrapping_add(b)));
    e[127] = 0u8.wrapping_sub(e.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)));
    e
}

fn base(width: u32, height: u32, refresh: u32, extended: bool) -> Option<[u8; 128]> {
    let timing = |refresh| timing(width, height, refresh);
    let (clock, vblank) = [refresh, 60].into_iter().map(timing).find(|&(clock, _)| clock <= MAX_CLOCK)?;
    let dpi = DENSITY.load(Ordering::Relaxed);
    let (wide_mm, high_mm) = (width * 254 / (dpi * 10), height * 254 / (dpi * 10));

    let mut e = [0u8; 128];
    e[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    e[8..10].copy_from_slice(&0x30aeu16.to_be_bytes()); // "LEN"
    e[10..12].copy_from_slice(&0x40a9u16.to_le_bytes()); // product
    e[16..20].copy_from_slice(&[12, 33, 1, 4]); // week 12 of 2023, EDID 1.4
    e[20..25].copy_from_slice(&[0xa5, (wide_mm / 10) as u8, (high_mm / 10) as u8, 120, 0x06]);
    e[25..35].copy_from_slice(&[0xee, 0x91, 0xa3, 0x54, 0x4c, 0x99, 0x26, 0x0f, 0x50, 0x54]); // sRGB
    e[38..54].fill(1); // no standard timings

    let low = |v: u32| v as u8;
    let high = |v: u32| (v >> 8) as u8;
    let d = &mut e[54..72];
    d[..2].copy_from_slice(&(clock as u16).to_le_bytes());
    d[2..5].copy_from_slice(&[low(width), low(HBLANK), high(width) << 4 | high(HBLANK)]);
    d[5..8].copy_from_slice(&[low(height), low(vblank), high(height) << 4 | high(vblank)]);
    d[8..12].copy_from_slice(&[low(HFRONT), low(HSYNC), (VFRONT as u8) << 4 | VSYNC as u8, 0]);
    d[12..15].copy_from_slice(&[low(wide_mm), low(high_mm), high(wide_mm) << 4 | high(high_mm)]);
    d[17] = 0x1a; // digital, separate syncs

    // Name, then the range of rates, then nothing.
    e[72..77].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
    e[77..90].copy_from_slice(b"LEN L156\n    ");
    e[90..95].copy_from_slice(&[0, 0, 0, 0xfd, 0]);
    e[95..108].copy_from_slice(&[48, 125, 30, 255, 70, 0, 0x0a, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20]);
    e[111] = 0x10;
    e[126] = u8::from(extended); // blocks that follow
    e[127] = 0u8.wrapping_sub(e.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)));
    Some(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Refresh rate that the first timing descriptor works out to.
    fn rate(e: &[u8]) -> u64 {
        let d = &e[54..72];
        let join = |low: u8, high: u8| u64::from(low) | u64::from(high) << 8;
        let across = join(d[2], d[4] >> 4) + join(d[3], d[4] & 15);
        let down = join(d[5], d[7] >> 4) + join(d[6], d[7] & 15);
        (join(d[0], d[1]) * 10_000 + across * down / 2) / (across * down)
    }

    #[test]
    fn states_the_mode_and_adds_up() {
        let e = edid(1920, 1200, 120).unwrap();
        assert_eq!(e.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)), 0);
        assert_eq!(rate(&e), 120);
        assert!(edid(0, 2160, 60).is_none());
        assert!(edid(20_000, 2160, 60).is_none());
        // A 15.6-inch panel at the usual density: 34 by 21 centimetres.
        assert_eq!(&e[21..23], &[44, 27]);
    }

    #[test]
    fn a_mode_too_big_for_the_first_block_goes_in_a_second() {
        // Past 4095 pixels, and past 655 MHz.
        for (width, height, refresh) in [(4112, 2584, 120), (5120, 2880, 60), (3840, 2160, 120)] {
            let e = edid(width, height, refresh).unwrap();
            assert_eq!(e.len(), 256);
            assert_eq!(e[126], 1);
            for block in e.chunks(128) {
                assert_eq!(block.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)), 0);
            }
            let id = &e[128..];
            assert_eq!(id[1..29].iter().fold(0u8, |sum, &b| sum.wrapping_add(b)), 0, "the section's own sum");
            let field = |at: usize| u64::from(u16::from_le_bytes([id[at], id[at + 1]])) + 1;
            assert_eq!((field(12), field(20)), (u64::from(width), u64::from(height)));
            let clock = u64::from(u32::from_le_bytes([id[8], id[9], id[10], 0])) + 1;
            let total = (field(12) + field(14)) * (field(20) + field(22));
            assert_eq!((clock * 10_000 + total / 2) / total, u64::from(refresh));
        }
    }
}
