//! ESXi's `COWD`: the file a snapshot's changes are in (`-delta.vmdk`), listed by a descriptor as `VMFSSPARSE`. It is
//! a header, a grain directory and tables of 4096 entries each, one entry a grain, which is usually one sector.
//! What it does not hold is the disk's under it, which the descriptor names.
use super::{bad, exactly, unsupported, Blocks, Kind, MAX_DIRECTORY, MAX_SIZE, SECTOR};
use std::cell::RefCell;
use std::fs::File;
use std::io;

pub(super) const MAGIC: &[u8] = b"COWD";
const PER_TABLE: u64 = 4096;

pub(super) fn open(file: File) -> io::Result<Blocks> {
    let length = file.metadata()?.len();
    let h = exactly(&file, 0, 32, "the header")?;
    let u32_at = |at: usize| u64::from(u32::from_le_bytes(h[at..at + 4].try_into().unwrap()));
    if &h[..4] != MAGIC {
        return Err(bad("a part of the disk is not an ESXi snapshot disk (COWD), as the descriptor says"));
    }
    if u32_at(4) != 1 {
        return Err(unsupported(format!("COWD version {} is not one notvm reads", u32_at(4))));
    }
    let (capacity, grain, gd, entries) = (u32_at(12), u32_at(16), u32_at(20), u32_at(24));
    if capacity == 0 || capacity > MAX_SIZE / SECTOR {
        return Err(bad("the image's size is not believable (up to 2 TiB is read)"));
    }
    if !grain.is_power_of_two() || grain > 4096 {
        return Err(bad("the image's layout is not believable"));
    }
    let needed = capacity.div_ceil(grain * PER_TABLE);
    if needed > MAX_DIRECTORY || entries < needed || gd == 0 || gd > length / SECTOR {
        return Err(bad("the image's grain directory is damaged"));
    }
    let bytes = exactly(&file, gd * SECTOR, needed as usize * 4, "the grain directory")?;
    let directory = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&e| {
            let table = u64::from(u32::from_le_bytes(e)) * SECTOR;
            let whole = table + PER_TABLE * 4 <= length;
            (table == 0 || whole).then_some(table).ok_or_else(|| bad("the image's grain directory is damaged"))
        })
        .collect::<io::Result<Vec<u64>>>()?;
    Ok(Blocks {
        file,
        data: None,
        length,
        size: capacity * SECTOR,
        block: grain * SECTOR,
        per_table: PER_TABLE,
        directory,
        // The entries are what a sparse VMDK's are, without the flag for zeros and without compression.
        kind: Kind::Vmdk { zeroed: false, packed: false },
        table: RefCell::default(),
        unpacked: RefCell::default(),
        parent: None,
        base: 0,
    })
}
