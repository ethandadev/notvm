//! The NVMe controller: registers, doorbells and the commands in guest memory they lead it to.
//!
//! The admin queues are set up and the controller enabled before the fuzzer's input is read, so that it finds
//! commands soon: a 64-byte command written at the start of memory and the admin doorbell rung is one.
#![no_main]

mod input;

use input::{Input, BASE, SIZE};
use libfuzzer_sys::fuzz_target;
use notvm_core::mem::GuestRam;
use notvm_devices::nvme::Nvme;
use notvm_devices::pci::PciFunction;
use std::fs::File;
use std::sync::Arc;

fuzz_target!(|data: &[u8]| {
    let ram = Arc::new(GuestRam::new(BASE, SIZE));
    // A disk of its own for each input, larger than the file, which grows as it is written to.
    let path = std::env::temp_dir().join(format!("notvm-fuzz-nvme-{}", std::process::id()));
    let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
    // Open, it needs no name, and leaves nothing behind.
    let _ = std::fs::remove_file(&path);
    let mut n = Nvme::new(ram.clone(), disk, 40, |_, _| (), "model", "serial", 4 << 20).unwrap();
    // Admin queues of 16 entries at the start of memory, and the controller on.
    n.bar_write(0, 0x24, 4, 0x000f_000f);
    n.bar_write(0, 0x28, 8, BASE);
    n.bar_write(0, 0x30, 8, BASE + 0x1000);
    n.bar_write(0, 0x14, 4, 0x0046_0001);
    let mut input = Input::new(data);
    for _ in 0..256 {
        let Some(op) = input.u8() else { break };
        let done = match op % 4 {
            0 => input.poke(&ram),
            // A doorbell: a queue's tail or a completion queue's head.
            1 => (|| {
                let which = u64::from(input.u8()? % 34);
                n.bar_write(0, 0x1000 + which * 4, 4, u64::from(input.u16()?));
                Some(())
            })(),
            // Any register, of any width.
            2 => (|| {
                let at = u64::from(input.u16()? & 0x3fff);
                let size = 1 << (input.u8()? % 4);
                n.bar_write(0, at, size, input.u64()?);
                Some(())
            })(),
            _ => (|| {
                let at = u64::from(input.u16()? & 0x3fff);
                n.bar_read(0, at, 1 << (input.u8()? % 4));
                Some(())
            })(),
        };
        if done.is_none() {
            break;
        }
    }
});
