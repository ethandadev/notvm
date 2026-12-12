//! A machine's memory in a file: the runs of it that hold something. What was never written is left out.

use std::io::{self, Read, Write};

/// The unit of leaving out: the Mac's page.
const PAGE: usize = 16 << 10;

fn blank(page: &[u8]) -> bool {
    // SAFETY: any bytes are valid `u64`s.
    let (head, words, tail) = unsafe { page.align_to::<u64>() };
    head.iter().chain(tail).all(|&b| b == 0) && words.iter().all(|&w| w == 0)
}

/// Write `memory`: its length, then each run as (offset, length, bytes), ended by a run of nothing.
pub fn write(out: &mut impl Write, memory: &[u8]) -> io::Result<()> {
    out.write_all(&(memory.len() as u64).to_le_bytes())?;
    let mut at = 0;
    while at < memory.len() {
        let page = &memory[at..(at + PAGE).min(memory.len())];
        if blank(page) {
            at += page.len();
            continue;
        }
        let mut end = at + page.len();
        while end < memory.len() && !blank(&memory[end..(end + PAGE).min(memory.len())]) {
            end = (end + PAGE).min(memory.len());
        }
        out.write_all(&(at as u64).to_le_bytes())?;
        out.write_all(&((end - at) as u64).to_le_bytes())?;
        out.write_all(&memory[at..end])?;
        at = end;
    }
    out.write_all(&[0; 16])
}

/// Read what [`write`] wrote into `memory`, which must be untouched: all zeros, and as long as what was saved.
pub fn read(input: &mut impl Read, memory: &mut [u8]) -> io::Result<()> {
    let damaged = || io::Error::new(io::ErrorKind::InvalidData, "the saved memory is damaged");
    let mut number = || -> io::Result<u64> {
        let mut b = [0; 8];
        input.read_exact(&mut b)?;
        Ok(u64::from_le_bytes(b))
    };
    if number()? != memory.len() as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the machine was suspended with another amount of memory",
        ));
    }
    loop {
        let mut head = [0; 16];
        input.read_exact(&mut head)?;
        let at = u64::from_le_bytes(head[..8].try_into().unwrap());
        let len = u64::from_le_bytes(head[8..].try_into().unwrap());
        if len == 0 {
            return Ok(());
        }
        let run = at.checked_add(len).and_then(|end| memory.get_mut(at as usize..end as usize)).ok_or_else(damaged)?;
        input.read_exact(run)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_holds_something_is_written() {
        let mut memory = vec![0; 8 * PAGE + 100];
        memory[PAGE + 1] = 1;
        memory[2 * PAGE] = 2;
        memory[8 * PAGE + 99] = 3;
        let mut file = Vec::new();
        write(&mut file, &memory).unwrap();
        // The length, two runs (two pages, and the odd end) with their headers, and the end mark.
        assert_eq!(file.len(), 8 + (16 + 2 * PAGE) + (16 + 100) + 16);
        let mut back = vec![0; memory.len()];
        read(&mut &file[..], &mut back).unwrap();
        assert!(back == memory);
    }

    #[test]
    fn a_cut_or_mismatched_file_is_refused() {
        let mut file = Vec::new();
        write(&mut file, &[5; PAGE]).unwrap();
        assert!(read(&mut &file[..file.len() - 1], &mut vec![0; PAGE]).is_err());
        assert!(read(&mut &file[..], &mut vec![0; 2 * PAGE]).is_err());
        let mut lying = (PAGE as u64).to_le_bytes().to_vec();
        lying.extend_from_slice(&u64::MAX.to_le_bytes());
        lying.extend_from_slice(&2u64.to_le_bytes());
        assert!(read(&mut &lying[..], &mut vec![0; PAGE]).is_err());
    }
}
