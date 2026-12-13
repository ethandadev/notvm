//! The xHCI controller and its keyboard and mouse: registers, doorbells, and the command and transfer rings in guest
//! memory they lead it to.
//!
//! The command ring, the event ring and the device context array are set up and the controller started before the
//! fuzzer's input is read, so that it finds commands soon: a TRB written at 0x1000 into memory, with its cycle bit
//! set, and the doorbell of slot 0 rung is one.
#![no_main]

mod input;

use input::{Input, BASE, SIZE};
use libfuzzer_sys::fuzz_target;
use notvm_core::mem::GuestRam;
use notvm_devices::pci::PciFunction;
use notvm_devices::xhci::Xhci;
use std::sync::Arc;

const OP: u64 = 0x20;
const DB: u64 = 0x1000;

fuzz_target!(|data: &[u8]| {
    let ram = Arc::new(GuestRam::new(BASE, SIZE));
    let (mut x, keys) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
    let (dcbaa, cmd, erst, events) = (BASE, BASE + 0x1000, BASE + 0x2000, BASE + 0x3000);
    let mut segment = [0u8; 16];
    segment[..8].copy_from_slice(&events.to_le_bytes());
    segment[8..12].copy_from_slice(&64u32.to_le_bytes());
    ram.write(erst, &segment);
    x.bar_write(0, OP + 0x30, 8, dcbaa);
    x.bar_write(0, OP + 0x18, 8, cmd | 1);
    x.bar_write(0, 0x2028, 4, 1);
    x.bar_write(0, 0x2038, 8, events);
    x.bar_write(0, 0x2030, 8, erst);
    x.bar_write(0, OP, 4, 1 | 4);
    let mut input = Input::new(data);
    for _ in 0..256 {
        let Some(op) = input.u8() else { break };
        let done = match op % 5 {
            0 | 1 => input.poke(&ram),
            // A doorbell: slot 0 runs the commands, the others an endpoint's transfers.
            2 => (|| {
                let slot = u64::from(input.u8()? % 17);
                x.bar_write(0, DB + slot * 4, 4, u64::from(input.u8()?));
                Some(())
            })(),
            // Any register, of either width.
            3 => (|| {
                let at = u64::from(input.u16()?) & 0xfffc;
                if input.u8()? & 1 == 0 {
                    x.bar_write(0, at, 4, input.u64()?);
                } else {
                    x.bar_read(0, at, 4);
                }
                Some(())
            })(),
            // A key, which goes to an interrupt endpoint if one is waiting.
            _ => (|| {
                keys.key(input.u8()?, input.u8()? & 1 != 0);
                Some(())
            })(),
        };
        if done.is_none() {
            break;
        }
    }
});
