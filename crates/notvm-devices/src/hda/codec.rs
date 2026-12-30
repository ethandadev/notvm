//! The codec behind the controller: one converter feeding one built-in speaker and, if the machine has one, a
//! built-in microphone feeding another. It identifies itself as a Realtek ALC269, the usual part in a laptop.

use notvm_core::state::{damaged, Reader, Writer};

const ROOT: u32 = 0;
const FUNCTION_GROUP: u32 = 1;
const CONVERTER: u32 = 2;
const SPEAKER: u32 = 3;
const RECORDER: u32 = 4;
const MICROPHONE: u32 = 5;

/// The loudest gain step, which is 0 dB. Each step below is 1 dB.
const FULL: u8 = 0x4a;
const MUTE: u8 = 0x80;

pub struct Codec {
    /// Left and right: gain step, and `MUTE`.
    gain: [u8; 2],
    format: u16,
    stream: u8,
    pin_control: u8,
    /// The capture side, on a machine that has a microphone.
    microphone: Option<Capture>,
}

struct Capture {
    gain: [u8; 2],
    format: u16,
    stream: u8,
    pin_control: u8,
}

impl Default for Codec {
    fn default() -> Codec {
        Codec { gain: [FULL; 2], format: 0x11, stream: 0, pin_control: 0, microphone: None }
    }
}

impl Codec {
    pub fn new(microphone: bool) -> Codec {
        let capture = Capture { gain: [FULL; 2], format: 0x11, stream: 0, pin_control: 0 };
        Codec { microphone: microphone.then_some(capture), ..Codec::default() }
    }

    /// What the guest has set: the volumes, formats and pins.
    pub fn save(&self, w: &mut Writer) {
        w.bytes(&self.gain);
        w.u16(self.format);
        w.u8(self.stream);
        w.u8(self.pin_control);
        if let Some(capture) = &self.microphone {
            w.bytes(&capture.gain);
            w.u16(capture.format);
            w.u8(capture.stream);
            w.u8(capture.pin_control);
        }
    }

    pub fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        self.gain = r.bytes()?.try_into().map_err(|_| damaged())?;
        (self.format, self.stream, self.pin_control) = (r.u16()?, r.u8()?, r.u8()?);
        if let Some(capture) = &mut self.microphone {
            capture.gain = r.bytes()?.try_into().map_err(|_| damaged())?;
            (capture.format, capture.stream, capture.pin_control) = (r.u16()?, r.u8()?, r.u8()?);
        }
        Ok(())
    }

    /// The verbs of the capture side's two widgets; `None` for any other.
    fn capture_verb(&mut self, node: u32, command: u32) -> Option<u32> {
        let capture = self.microphone.as_mut()?;
        let (long, short) = ((command >> 8) & 0xfff, (command >> 16) & 0xf);
        let (byte, word) = (command as u8, command as u16);
        match (node, short) {
            (RECORDER, 0x2) => capture.format = word,
            (RECORDER, 0xa) => return Some(capture.format as u32),
            // The amplifier is on the converter's input.
            (RECORDER, 0x3) if word & 1 << 14 != 0 => {
                for (side, bit) in [(0, 1 << 13), (1, 1 << 12)] {
                    if word & bit != 0 {
                        capture.gain[side] = byte;
                    }
                }
            }
            (RECORDER, 0xb) => return Some(capture.gain[(word & 1 << 13 == 0) as usize] as u32),
            _ => match (node, long) {
                // What the converter listens to.
                (RECORDER, 0xf02) => return Some(MICROPHONE),
                (RECORDER, 0xf06) => return Some(capture.stream as u32),
                (RECORDER, 0x706) => capture.stream = byte,
                (MICROPHONE, 0xf07) => return Some(capture.pin_control as u32),
                (MICROPHONE, 0x707) => capture.pin_control = byte,
                // A microphone fixed inside the machine.
                (MICROPHONE, 0xf1c) => return Some(0x90a6_0130),
                (RECORDER | MICROPHONE, 0xf00) => return Some(self.parameter(node, byte)),
                _ => return None,
            },
        }
        Some(0)
    }

    /// Answer one command from the controller.
    pub fn verb(&mut self, command: u32) -> u32 {
        // Only codec 0 exists.
        if command >> 28 != 0 {
            return 0;
        }
        let node = (command >> 20) & 0x7f;
        let (long, short) = ((command >> 8) & 0xfff, (command >> 16) & 0xf);
        let (byte, word) = (command as u8, command as u16);
        if let Some(answer) = self.capture_verb(node, command) {
            return answer;
        }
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
            // One function group at node 1; its widgets from node 2.
            (ROOT, 0x04) => FUNCTION_GROUP << 16 | 1,
            (FUNCTION_GROUP, 0x04) => CONVERTER << 16 | if self.microphone.is_some() { 4 } else { 2 },
            // A stereo input converter with a volume control, formats of its own and one input, and its pin.
            (RECORDER, 0x09) => 0x0010_051b,
            (RECORDER, 0x0a) => 0x0002_0060,
            (RECORDER, 0x0b) => 1,
            (RECORDER, 0x0d) => 1 << 31 | 3 << 16 | (FULL as u32) << 8 | FULL as u32,
            (RECORDER, 0x0e) => 1,
            (RECORDER, 0x0f) => 0x0000_000f,
            (MICROPHONE, 0x09) => 0x0040_0001,
            // The pin can take an input.
            (MICROPHONE, 0x0c) => 0x20,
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

    /// Apply the guest's recording level to 16-bit stereo samples from the microphone.
    pub fn apply_capture_volume(&self, samples: &mut [u8]) {
        if let Some(capture) = &self.microphone {
            scale(capture.gain, samples);
        }
    }

    /// Apply the guest's volume to 16-bit stereo samples.
    pub fn apply_volume(&self, samples: &mut [u8]) {
        scale(self.gain, samples);
    }
}

fn scale(gain: [u8; 2], samples: &mut [u8]) {
    let scale =
        gain.map(
            |g| {
                if g & MUTE != 0 {
                    0.0
                } else {
                    10f32.powf((g & 0x7f).min(FULL) as f32 / 20.0 - FULL as f32 / 20.0)
                }
            },
        );
    if scale == [1.0; 2] {
        return;
    }
    for (i, sample) in samples.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let value = i16::from_le_bytes(*sample) as f32 * scale[i % 2];
        *sample = (value as i16).to_le_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        let microphone = Some(Capture { gain: [6, 7], format: 8, stream: 9, pin_control: 10 });
        let codec = Codec { gain: [1, 2], format: 3, stream: 4, pin_control: 5, microphone };
        let mut w = Writer::default();
        codec.save(&mut w);
        crate::pci::saved::pinned("the sound card's codec", &w.0, (28, 0xefa1_65f2_da79_84ee));
    }
}
