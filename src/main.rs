mod hv;

use hv::ffi::*;
use hv::{Vcpu, Vm};

const RAM_BASE: u64 = 0x4000_0000;
const RAM_SIZE: usize = 2 * 1024 * 1024;
const UART_BASE: u64 = 0x0900_0000;

// Tiny arm64 encoder for the hello-world guest.
fn movz_x(rd: u32, imm: u32, shift16: u32) -> u32 {
    0xD280_0000 | (shift16 << 21) | (imm << 5) | rd
}
fn movz_w(rd: u32, imm: u32) -> u32 {
    0x5280_0000 | (imm << 5) | rd
}
const STRB_W0_X1: u32 = 0x3900_0020;
const HVC_0: u32 = 0xD400_0002;

fn hello_guest(msg: &str) -> Vec<u8> {
    let mut code = vec![movz_x(1, (UART_BASE >> 16) as u32, 1)];
    for b in msg.bytes() {
        code.push(movz_w(0, b as u32));
        code.push(STRB_W0_X1);
    }
    code.push(HVC_0);
    code.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let vm = Vm::new()?;

    let ram = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            RAM_SIZE,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_ANON | libc::MAP_PRIVATE,
            -1,
            0,
        )
    } as *mut u8;
    assert!(ram != libc::MAP_FAILED as *mut u8, "mmap failed");

    let code = hello_guest("hello from notvm\n");
    unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), ram, code.len());
        vm.map(ram, RAM_BASE, RAM_SIZE, HV_MEMORY_READ | HV_MEMORY_WRITE | HV_MEMORY_EXEC)?;
    }

    let vcpu = Vcpu::new()?;
    vcpu.set_reg(HV_REG_PC, RAM_BASE)?;
    vcpu.set_reg(HV_REG_CPSR, 0x3c5)?; // EL1h, all interrupts masked

    loop {
        let exit = vcpu.run()?;
        if exit.reason != HV_EXIT_REASON_EXCEPTION {
            eprintln!("unexpected exit reason {}", exit.reason);
            break;
        }
        let esr = exit.exception.syndrome;
        match esr >> 26 {
            0x24 => {
                // Data abort: MMIO access.
                let write = esr & (1 << 6) != 0;
                let srt = ((esr >> 16) & 0x1f) as u32;
                if exit.exception.physical_address == UART_BASE && write {
                    let v = if srt == 31 { 0 } else { vcpu.get_reg(HV_REG_X0 + srt)? };
                    print!("{}", v as u8 as char);
                }
                let pc = vcpu.get_reg(HV_REG_PC)?;
                vcpu.set_reg(HV_REG_PC, pc + 4)?;
            }
            0x16 => break, // HVC: guest says it's done
            ec => {
                eprintln!("unhandled exception class 0x{ec:x}, esr=0x{esr:x}");
                break;
            }
        }
    }
    Ok(())
}
