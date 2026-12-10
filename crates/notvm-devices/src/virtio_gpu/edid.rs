//! The EDID of the monitor the display adapter says it drives. It is how the guest learns the refresh rate it may
//! draw at.

/// The longest pixel clock a timing descriptor can state, in units of 10 kHz.
const MAX_CLOCK: u64 = 0xffff;

/// One `width`×`height` mode with reduced blanking, at `refresh` Hz or at 60 if the clock for that does not fit.
/// `None` if the size cannot be described.
pub fn edid(width: u32, height: u32, refresh: u32) -> Option<[u8; 128]> {
    if width > 4095 || height > 4095 {
        return None;
    }
    let (hblank, hfront, hsync) = (160u32, 48u32, 32u32);
    let (vfront, vsync) = (3u32, 6u32);
    let timing = |refresh: u32| {
        // At least 460 µs of vertical blanking, as CVT reduced blanking asks.
        let busy = u64::from(refresh) * 460;
        let vblank = (u64::from(height) * busy / (1_000_000 - busy) + 1).max(u64::from(vfront + vsync + 6)) as u32;
        let clock = u64::from(width + hblank) * u64::from(height + vblank) * u64::from(refresh) / 10_000;
        (clock, vblank)
    };
    let (clock, vblank) = [refresh, 60].into_iter().map(timing).find(|&(clock, _)| clock <= MAX_CLOCK)?;
    // About 110 dots per inch.
    let (wide_mm, high_mm) = (width * 254 / 1100, height * 254 / 1100);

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
    d[2..5].copy_from_slice(&[low(width), low(hblank), high(width) << 4 | high(hblank)]);
    d[5..8].copy_from_slice(&[low(height), low(vblank), high(height) << 4 | high(vblank)]);
    d[8..12].copy_from_slice(&[low(hfront), low(hsync), (vfront as u8) << 4 | vsync as u8, 0]);
    d[12..15].copy_from_slice(&[low(wide_mm), low(high_mm), high(wide_mm) << 4 | high(high_mm)]);
    d[17] = 0x1a; // digital, separate syncs

    // Name, then the range of rates, then nothing.
    e[72..77].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
    e[77..90].copy_from_slice(b"LEN L156\n    ");
    e[90..95].copy_from_slice(&[0, 0, 0, 0xfd, 0]);
    e[95..108].copy_from_slice(&[48, 125, 30, 255, 70, 0, 0x0a, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20]);
    e[111] = 0x10;
    e[127] = 0u8.wrapping_sub(e.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)));
    Some(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Refresh rate that the first timing descriptor works out to.
    fn rate(e: &[u8; 128]) -> u64 {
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
        assert_eq!(rate(&edid(3840, 2160, 120).unwrap()), 60, "too fast a clock to state");
        assert!(edid(4096, 2160, 60).is_none());
    }
}
