//! The codec behind the controller: one converter feeding one built-in speaker. It identifies itself as a Realtek
//! ALC269, the usual part in a laptop.

const ROOT: u32 = 0;
const FUNCTION_GROUP: u32 = 1;
const CONVERTER: u32 = 2;
const SPEAKER: u32 = 3;

/// The loudest gain step, which is 0 dB. Each step below is 1 dB.
const FULL: u8 = 0x4a;
const MUTE: u8 = 0x80;

pub struct Codec {
    /// Left and right: gain step, and `MUTE`.
    gain: [u8; 2],
    format: u16,
    stream: u8,
    pin_control: u8,
}

impl Default for Codec {
    fn default() -> Codec {
        Codec { gain: [FULL; 2], format: 0x11, stream: 0, pin_control: 0 }
    }
}

impl Codec {
    /// Answer one command from the controller.
    pub fn verb(&mut self, command: u32) -> u32 {
        // Only codec 0 exists.
        if command >> 28 != 0 {
            return 0;
        }
        let node = (command >> 20) & 0x7f;
        let (long, short) = ((command >> 8) & 0xfff, (command >> 16) & 0xf);
        let (byte, word) = (command as u8, command as u16);
        // Verbs of four bits carry sixteen bits of payload, the others twelve and eight.
        match short {
            0x2 if node == CONVERTER => self.format = word,
            0xa if node == CONVERTER => return self.format as u32,
            0x3 if node == CONVERTER && word & 1 << 15 != 0 => {
                for (side, bit) in [(0, 1 << 13), (1, 1 << 12)] {
                    if word & bit != 0 {
                        self.gain[side] = byte;
                    }
                }
            }
            0xb if node == CONVERTER => return self.gain[(word & 1 << 13 == 0) as usize] as u32,
            _ => match long {
                0xf00 => return self.parameter(node, byte),
                // The speaker is fed by the converter.
                0xf02 if node == SPEAKER => return CONVERTER,
                0xf06 if node == CONVERTER => return self.stream as u32,
                0x706 if node == CONVERTER => self.stream = byte,
                0xf07 if node == SPEAKER => return self.pin_control as u32,
                0x707 if node == SPEAKER => self.pin_control = byte,
                // Where the pin goes: a speaker fixed inside the machine.
                0xf1c if node == SPEAKER => return 0x9017_0110,
                0xf20 if node == FUNCTION_GROUP => return 0x17aa_2315,
                _ => {}
            },
        }
        0
    }

    fn parameter(&self, node: u32, id: u8) -> u32 {
        match (node, id) {
            (ROOT, 0x00) => 0x10ec_0269,
            (ROOT, 0x02) => 0x0010_0100,
            // One function group at node 1; two widgets from node 2.
            (ROOT, 0x04) => FUNCTION_GROUP << 16 | 1,
            (FUNCTION_GROUP, 0x04) => CONVERTER << 16 | 2,
            // The amplifier range for what has none of its own. Linux asks it for the PC beeper's slider, and without
            // one the whole mixer fails to load.
            (FUNCTION_GROUP, 0x0d) => 1 << 31 | 3 << 16 | (FULL as u32) << 8 | FULL as u32,
            // An audio function group.
            (FUNCTION_GROUP, 0x05) => 1,
            // Widgets: a stereo output converter with a volume control and formats of its own, and a pin with one input.
            (CONVERTER, 0x09) => 0x0000_041d,
            // Power states D0 to D3, which a function group has to report.
            (FUNCTION_GROUP | CONVERTER, 0x0f) => 0x0000_000f,
            (SPEAKER, 0x09) => 0x0040_0101,
            // 44.1 and 48 kHz, 16 bits, PCM.
            (FUNCTION_GROUP | CONVERTER, 0x0a) => 0x0002_0060,
            (FUNCTION_GROUP | CONVERTER, 0x0b) => 1,
            // The pin can drive an output.
            (SPEAKER, 0x0c) => 0x10,
            (SPEAKER, 0x0e) => 1,
            // Mutable; 0 dB at the top; steps of 1 dB.
            (CONVERTER, 0x12) => 1 << 31 | 3 << 16 | (FULL as u32) << 8 | FULL as u32,
            _ => 0,
        }
    }

    /// Apply the guest's volume to 16-bit stereo samples.
    pub fn apply_volume(&self, samples: &mut [u8]) {
        let scale = self.gain.map(|g| {
            if g & MUTE != 0 {
                0.0
            } else {
                10f32.powf((g & 0x7f).min(FULL) as f32 / 20.0 - FULL as f32 / 20.0)
            }
        });
        if scale == [1.0; 2] {
            return;
        }
        for (i, sample) in samples.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let value = i16::from_le_bytes(*sample) as f32 * scale[i % 2];
            *sample = (value as i16).to_le_bytes();
        }
    }
}
